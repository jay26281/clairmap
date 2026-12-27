// 前台写命令与后台推进的让行（gui.md 第 6.16 节“后台推进”，BUG-11）：本窗口有写命令在跑时，后台循环不发调用，
// 写命令结束时唤醒它。与 Rust 一侧的通道换成桩：命令清单由测试给出，命令调用挂起到测试放行。

import { beforeEach, describe, expect, it, vi } from "vitest";

import { resumeOffered, rulesChangedMode } from "./findings";
import type { ManifestEntry } from "./ipc";

let manifest: ManifestEntry[] = [];
const pending = new Map<string, () => void>();
/** 挂起的命令放行时给的结果（缺省成功、无数据）。 */
const replies = new Map<string, unknown>();
/** 挂起的命令发出时带的参数。 */
const sentParams = new Map<string, unknown>();
/** 挂起到测试放行的命令；启动时取项目、统计等其余调用立即返回。 */
const HELD = new Set(["finding.run", "extract.run", "import", "doc.delete", "pipeline.run", "doc.list"]);

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  commandManifest: () => Promise.resolve(manifest),
  displayRules: () => Promise.resolve({ names: [[0, 31]], content: [[0, 8]] }),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string, params?: unknown) =>
    !HELD.has(name)
      ? Promise.resolve({ ok: true, data: name === "project.list" ? { projects: [], current_id: null } : null, notices: [], suggestions: [] })
      : new Promise((resolve) => {
          sentParams.set(name, params);
          pending.set(name, () => resolve(replies.get(name) ?? { ok: true, data: null, notices: [], suggestions: [] }));
        }),
  runWithPassword: () => Promise.resolve({ ok: true, notices: [], suggestions: [] }),
}));

const state = await import("./state.svelte");

function entry(name: string, effect: ManifestEntry["effect"]): ManifestEntry {
  return { name, effect, scope: "project", password_input: false };
}

async function settle(name: string): Promise<void> {
  const release = pending.get(name);
  expect(release, `${name} 应当在等待`).toBeDefined();
  pending.delete(name);
  release!();
  await Promise.resolve();
}

describe("前台写命令期间后台推进让行", () => {
  beforeEach(async () => {
    pending.clear();
    replies.clear();
    manifest = [
      entry("project.list", "read_only"),
      entry("doc.list", "read_only"),
      entry("pipeline.run", "write"),
      entry("finding.run", "write"),
      entry("import", "write"),
      entry("doc.delete", "destructive"),
    ];
    await state.start();
  });

  it("plt_019 风险分析、导入、删除在跑时算前台写命令，结束时唤醒后台（BUG-11）", async () => {
    const woke: string[] = [];
    const off = state.onWriteDone(() => woke.push("wake"));
    expect(state.foregroundBusy()).toBe(false);
    for (const name of ["finding.run", "import", "doc.delete"] as const) {
      const call = state.call(name, {});
      expect(state.foregroundBusy(), name).toBe(true);
      await settle(name);
      await call;
      expect(state.foregroundBusy(), name).toBe(false);
    }
    expect(woke).toEqual(["wake", "wake", "wake"]);
    off();
  });

  it("plt_019 后台推进本身与只读命令不算前台写命令", async () => {
    for (const name of ["pipeline.run", "doc.list"] as const) {
      const call = state.call(name, {});
      expect(state.foregroundBusy(), name).toBe(false);
      await settle(name);
      await call;
    }
  });

  it("plt_019 两条写命令叠在一起时，两条都结束才不算忙", async () => {
    const first = state.call("finding.run", {});
    const second = state.call("import", {});
    await settle("finding.run");
    await first;
    expect(state.foregroundBusy()).toBe(true);
    await settle("import");
    await second;
    expect(state.foregroundBusy()).toBe(false);
  });
});

describe("风险分析是前台长任务（BUG-11）", () => {
  beforeEach(async () => {
    pending.clear();
    replies.clear();
    sentParams.clear();
    manifest = [entry("project.list", "read_only"), entry("finding.run", "write"), entry("extract.run", "write"), entry("import", "write")];
    await state.start();
    state.app.activity = [];
    state.app.findingRun = null;
  });

  const result = { documents: 9, findings_new: 8, findings_changed: 0, findings_gone: 0, pending: 0, failed: 0, caught_up: true, interrupted: false };

  it("plt_019 在跑时登记成前台任务，带进度标记，任务面板与发现页都看得到", async () => {
    replies.set("finding.run", { ok: true, data: result, notices: [], suggestions: [] });
    const run = state.startFindingRun({ all: true });
    expect(state.app.job?.kind).toBe("finding");
    expect(state.app.job?.token).toBeTruthy();
    expect(state.findingRunning()).toBe(true);
    // 同一时间只有一个长操作：再点不会再发
    expect(await state.startFindingRun({ all: true })).toBeNull();
    await settle("finding.run");
    await run;
    expect(state.app.job).toBeNull();
    expect(state.findingRunning()).toBe(false);
    expect(state.app.activity[0]?.kind).toBe("finding");
    expect(state.app.activity[0]?.ok).toBe(true);
    expect(state.app.activity[0]?.route).toEqual({ page: "findings", filters: {} });
  });

  it("plt_019 结果留在应用状态里（离开发现页再回来仍在）：跑完、失败、停止各有说明", async () => {
    replies.set("finding.run", { ok: true, data: result, notices: [], suggestions: [] });
    let run = state.startFindingRun({ all: true });
    await settle("finding.run");
    await run;
    const done = state.app.findingRun;
    expect(done?.ok).toBe(true);
    expect(done?.text).toContain("9");

    replies.set("finding.run", { ok: false, error: { code: "BUSY", message: "项目正忙" }, notices: [], suggestions: [] });
    run = state.startFindingRun({ stale: true });
    // 新的一次开始时清掉上一次的结果
    expect(state.app.findingRun).toBeNull();
    await settle("finding.run");
    await run;
    expect(state.app.findingRun?.ok).toBe(false);
    expect(state.app.findingRun?.text).toBe("项目正忙");
    expect(state.app.findingRun!.stamp).toBeGreaterThan(done!.stamp);

    replies.set("finding.run", { ok: true, data: { ...result, caught_up: false, interrupted: true }, notices: [], suggestions: [] });
    run = state.startFindingRun({ all: true });
    await settle("finding.run");
    await run;
    expect(state.app.findingRun?.ok).toBe(true);
    expect(state.app.findingRun?.text).toContain("停止");
  });

  it("grf_008 还有没处理完的：不管这次怎么停的，回执都写份数，不报另一个剩余数", () => {
    const queued = { ...result, documents: 0, caught_up: false, unfinished: 8, unfinished_sandbox: 8 };
    for (const patch of [{}, { pending: 3 }, { interrupted: true, pending: 3 }, { yielded: true, pending: 3 }, { reextract_first: 2 }, { reextracting: 2 }, { rules_changed: { recalculating: false, documents: 3 } }, { waiting_upstream: 2, upstream_failed: { extract: 1, graph: 0 } }]) {
      for (const background of [true, false]) {
        const text = state.findingRunText({ ...queued, ...patch }, background);
        expect(text.startsWith("还有 8 份资料没处理完，现在还不能下结论"), text).toBe(true);
        expect(text, "写明原因").toContain("沙箱不可用");
        expect(text).not.toMatch(/(?:剩余|还剩) ?[037](?!\d)/u);
      }
    }
    expect(state.findingRunText(result, true)).not.toContain("没处理完");
    const cleaning = state.findingRunText({ ...result, caught_up: false, cleaning: true }, true);
    expect(cleaning).toContain("删掉的资料还在清理，结果可能还会变");
    expect(state.findingRunText({ ...queued, cleaning: true }, true)).toMatch(/没处理完.*还在清理/u);
  });

  it("grf_008 点了重抽，上一次说要先重抽的回执就清掉", async () => {
    replies.set("finding.run", { ok: true, data: { ...result, documents: 0, caught_up: false, reextract_first: 15 }, notices: [], suggestions: [] });
    const run = state.startFindingRun({});
    await settle("finding.run");
    await run;
    expect(state.app.findingRun?.reextract).toBe(true);
    const extract = state.startExtract({ stale: true });
    expect(state.app.findingRun).toBeNull();
    await settle("extract.run");
    await extract;
    expect(state.app.findingRun).toBeNull();
  });

  it("plt_019 停下后照实写保存了几份、还剩几份，并且能继续（BUG-11 复验问题 A）", async () => {
    const stopped = { ...result, documents: 0, findings_new: 0, pending: 9, caught_up: false, interrupted: true };
    replies.set("finding.run", { ok: true, data: stopped, notices: [], suggestions: [] });
    let run = state.startFindingRun({ all: true });
    await settle("finding.run");
    await run;
    const text = state.app.findingRun?.text ?? "";
    expect(text).toContain("已停止");
    expect(text).toContain("保存了 0 份");
    expect(text).toContain("还剩 9 份");
    expect(text).toContain("继续风险分析");
    expect(text).not.toContain("后台会接着做");
    // 停下后核心把覆盖记成 pending：没有分析在跑，发现页给“继续”
    const coverage = { projection: "current", risk: "pending", pending_documents: 9, stale_findings: 0 } as const;
    expect(state.findingRunning()).toBe(false);
    expect(resumeOffered(coverage, state.findingRunning())).toBe(true);
    // 点“继续”：不带 all/stale 再发 finding.run（核心接着做上次的计划），照样是前台任务
    replies.set("finding.run", { ok: true, data: { ...result, documents: 9 }, notices: [], suggestions: [] });
    run = state.startFindingRun({});
    expect(state.app.job?.kind).toBe("finding");
    expect(resumeOffered(coverage, state.findingRunning())).toBe(false);
    const sent = sentParams.get("finding.run") as Record<string, unknown>;
    expect(sent.all).toBeUndefined();
    expect(sent.stale).toBeUndefined();
    await settle("finding.run");
    await run;
    expect(state.app.findingRun?.text).toContain("处理 9 份资料");
    // 覆盖不是 pending 时不给
    expect(resumeOffered({ ...coverage, risk: "current", pending_documents: 0 }, false)).toBe(false);
    expect(resumeOffered(undefined, false)).toBe(false);
  });

  it("plt_019 分析了 0 份、还有剩余时，后台不做风险分析就不写“后台会接着做”（BUG-11 复验问题 B）", () => {
    const yielded = { ...result, documents: 0, findings_new: 0, pending: 8, caught_up: false, yielded: true };
    const quiet = state.findingRunText(yielded, false);
    expect(quiet).not.toContain("后台会接着做");
    expect(quiet).toContain("保存了 0 份");
    expect(quiet).toContain("还剩 8 份");
    expect(quiet).toContain("继续风险分析");
    // 没让开、只是没做完：同样不写，写明要点“继续”
    const more = state.findingRunText({ ...yielded, yielded: false }, false);
    expect(more).not.toContain("后台会接着做");
    expect(more).toContain("继续风险分析");
    // 后台真会接着做风险分析时才写
    expect(state.findingRunText({ ...yielded, yielded: false }, true)).toContain("后台会接着做");
    // 做完了不写
    expect(state.findingRunText(result, true)).not.toContain("后台会接着做");
    // 换版后头一次只核了处数的，写明是哪几条
    expect(state.findingRunText(result, true)).not.toContain("只核了处数");
    expect(state.findingRunText({ ...result, count_only: ["fnd_a", "fnd_b"] }, true)).toContain("fnd_a、fnd_b");
  });

  it("grf_008 规则变了：没开始时全部重算，停下时继续，只剩失败的不算规则变了", () => {
    const coverage = { projection: "current", risk: "current", pending_documents: 0, stale_findings: 0 } as const;
    expect(rulesChangedMode(coverage)).toBeNull();
    // 旧发现数是 0 也要给
    expect(rulesChangedMode({ ...coverage, risk: "rules_changed", rules_changed: { recalculating: false, documents: 3 } })).toBe("all");
    expect(rulesChangedMode({ ...coverage, risk: "pending", rules_changed: { recalculating: true, documents: 0 } })).toBe("resume");
    expect(rulesChangedMode({ ...coverage, risk: "pending", rules_changed: { recalculating: false, documents: 3 } })).toBe("all");
    expect(rulesChangedMode({ ...coverage, risk: "pending", stale_findings: 1, failed: 2 })).toBeNull();
    // 剩下的旧发现在等图谱发布，再全部重算也消不掉
    expect(rulesChangedMode({ ...coverage, stale_findings: 1 })).toBeNull();
    // 旧核心不带这个字段
    expect(rulesChangedMode({ ...coverage, risk: "rules_changed", stale_findings: 3 })).toBe("all");
  });

  it("grf_008 只差按新规则重算时，回执不写“这次没做完”", () => {
    const changed = { ...result, documents: 0, caught_up: false };
    const prompt = state.findingRunText({ ...changed, rules_changed: { recalculating: false, documents: 3 } }, true);
    expect(prompt).toContain("全部重算一次，还差 3 份资料");
    expect(prompt).not.toContain("没做完");
    // 又有资料图谱放不下时，两个原因都写。
    const unpublished = { total: 1, tables: 1, waiting_risk: 0, documents: [] };
    const both = state.findingRunText({ ...changed, unpublished, rules_changed: { recalculating: false, documents: 3 } }, true);
    expect(both).toContain("图谱放不下");
    expect(both).toContain("还差 3 份资料");
    const failed = state.findingRunText({ ...changed, failed: 2 }, false);
    expect(failed).toContain("有 2 项失败");
    expect(failed).not.toContain("没做完");
    // 还有待办时照旧写没做完
    expect(state.findingRunText({ ...changed, pending: 4, rules_changed: { recalculating: true, documents: 0 } }, false)).toContain("继续风险分析");
  });

  it("grf_008 要先重抽时，回执只说重抽，不叫人接着点", () => {
    const text = state.findingRunText({ ...result, documents: 0, caught_up: false, reextract_first: 15, waiting_upstream: 15, rules_changed: { recalculating: false, documents: 10 } }, false);
    expect(text).toContain("15 份资料的抽取规则变过，要先重抽");
    expect(text).not.toContain("继续风险分析");
    expect(text).not.toContain("全部重算");
    expect(text).not.toContain("0 份");
  });

  it("grf_008 有资料在重抽时，回执也写这次已经保存了几份", () => {
    expect(state.findingRunText({ ...result, documents: 6, caught_up: false, reextracting: 9 }, false)).toContain("6 份");
    expect(state.findingRunText({ ...result, documents: 0, caught_up: false, reextracting: 9 }, false)).not.toContain("0 份");
  });

  it("grf_008 没有资料待办时，回执不写“还剩 0 份”", () => {
    const zero = { ...result, documents: 2, pending: 0, caught_up: false };
    for (const patch of [{}, { interrupted: true }, { yielded: true }, { waiting_upstream: 2 }, { shared_pending: true }]) {
      expect(state.findingRunText({ ...zero, ...patch }, false)).not.toMatch(/(^|[^0-9])0 份/);
    }
    expect(state.findingRunText({ ...zero, waiting_upstream: 2 }, false)).toContain("2 份资料在等图谱");
    expect(state.findingRunText({ ...zero, waiting_upstream: 2 }, false)).not.toContain("继续风险分析");
    expect(state.findingRunText({ ...zero, shared_pending: true }, false)).toContain("跨资料的发现还没算完");
  });

  it("消失 0 条时不带“已处置的仍列出”那段说明，有消失的才带（#317）", () => {
    expect(state.findingRunText(result, true)).not.toContain("已处置的仍按");
    const gone = state.findingRunText({ ...result, findings_gone: 4 }, true);
    expect(gone).toContain("消失 4");
    expect(gone).toContain("已处置的仍按“已处置”列出");
  });

  it("plt_019 结束时才问后台会不会接着做，不给时按不会", async () => {
    replies.set("finding.run", { ok: true, data: { ...result, documents: 0, pending: 8, caught_up: false, yielded: true }, notices: [], suggestions: [] });
    let run = state.startFindingRun({ all: true });
    await settle("finding.run");
    await run;
    expect(state.app.findingRun?.text).not.toContain("后台会接着做");
    replies.set("finding.run", { ok: true, data: { ...result, documents: 3, pending: 5, caught_up: false }, notices: [], suggestions: [] });
    run = state.startFindingRun({}, () => true);
    await settle("finding.run");
    await run;
    expect(state.app.findingRun?.text).toContain("后台会接着做");
  });

  it("plt_019 另有长操作在跑时不开始风险分析", async () => {
    state.app.job = { kind: "import", token: "job-x", progress: null, projectId: null, startedAt: 0 };
    expect(await state.startFindingRun({ all: true })).toBeNull();
    expect(pending.has("finding.run")).toBe(false);
    state.app.job = null;
  });
});
