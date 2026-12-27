// 发现页一次只给一步：该先重抽时不叫人先算风险；哪里都不写“0 份”。
// REQ: GRF-008、PLT-019
import { mount, tick, unmount } from "svelte";
import { beforeEach, describe, expect, test, vi } from "vitest";
import Findings from "../pages/Findings.svelte";
import Overview from "../pages/Overview.svelte";
import { emptyText, exportCaveat, type FindingCoverage, type FindingStats, findingStep } from "./findings";
import { t } from "./i18n";
import { overviewFindingsText } from "./overview-findings";
import { chainLeft, type PipelineStatus, riskProgress } from "./pipeline";

const { app, archived, paused, stall, nudgeRunner, setAllPaused, freshPipeline, call, navigate, openFailures, startExtract, startFindingRun } = vi.hoisted(() => ({
  archived: { on: false },
  paused: { on: false },
  stall: { why: null as { why: string; message?: string } | null },
  nudgeRunner: vi.fn(),
  setAllPaused: vi.fn(),
  freshPipeline: vi.fn(() => Promise.resolve()),
  navigate: vi.fn(),
  openFailures: vi.fn(),
  app: { currentId: "project", stats: { project_id: "project", documents: 15, files: 15, notes: 0, total_size: 10, batches: 1, parse: [], attention: {} }, job: null as unknown, findingRun: null as unknown, route: { page: "findings", filters: {} } },
  call: vi.fn(),
  startExtract: vi.fn(),
  startFindingRun: vi.fn(),
}));
vi.mock("./state.svelte", async () => {
  // 正在跑的活要是响应式的：命令一结束，页面就该跟着换
  const { fromStore, writable } = await import("svelte/store");
  const job = fromStore(writable<unknown>(null));
  Object.defineProperty(app, "job", { get: () => job.current, set: (next: unknown) => (job.current = next) });
  return {
  app,
  available: () => true,
  availableAll: () => true,
  call,
  callUrgent: call,
  readRound: () => ({ call, drop: vi.fn() }),
  callBackground: call,
  currentRules: () => ({ names: [], content: [] }),
  entityTotals: () => Promise.resolve(null),
  entityType: () => ({ name: "" }),
  findingRunning: () => false,
  goBack: vi.fn(),
  goForward: vi.fn(),
  hasArg: () => true,
  hasProjectOutput: () => true,
  navigate,
  openFailures,
  openNote: vi.fn(),
  refreshStats: () => Promise.resolve(null),
  stage: vi.fn(),
  openOverlay: vi.fn(),
  projectArchived: () => archived.on,
  pushNotice: vi.fn(),
  replaceRoute: vi.fn(),
  setInspectorOpen: vi.fn(),
  startExtract,
  startFindingRun,
  withProject: (params: object) => params,
  };
});
vi.mock("./pipeline-state.svelte", async () => {
  const { fromStore, writable } = await import("svelte/store");
  const status = fromStore(writable<unknown>(null));
  return { anyPaused: () => paused.on, currentStatus: () => status.current, freshPipeline, isPaused: () => paused.on, currentStall: () => stall.why, nudgeRunner, setAllPaused, pipeline: { riskRuns: 0, running: false }, refreshPipeline: vi.fn(), setStatus: (next: unknown) => (status.current = next) };
});
vi.mock("./ipc", () => ({ pickPaths: vi.fn() }));

const base: FindingCoverage = { projection: "current", risk: "current", pending_documents: 0, stale_findings: 0 };
const rules = { recalculating: false, documents: 10 };

function stats(coverage: FindingCoverage, high: number): FindingStats {
  return { by_type: [], by_severity: high > 0 ? [{ code: "high", count: high }] : [], by_band: [], by_state: [], excluded: [], coverage };
}

function elements(root: Node): HTMLElement[] {
  return Array.from(root.childNodes).flatMap((child) => [...(child instanceof Element ? [child as HTMLElement] : []), ...elements(child)]);
}

/** 覆盖说明那几块里的按钮与文字。 */
async function show(patch: Partial<FindingCoverage>, high: number, check: (text: string, buttons: HTMLButtonElement[]) => void): Promise<void> {
  const coverage = { ...base, ...patch };
  call.mockImplementation((name: string) =>
    Promise.resolve({ ok: true, data: name === "finding.stats" ? stats(coverage, high) : { items: [], coverage }, notices: [], suggestions: [] }),
  );
  const root = document.createElement("div");
  document.body.appendChild(root);
  const view = mount(Findings, { target: root });
  try {
    for (let turn = 0; turn < 12; turn += 1) {
      await Promise.resolve();
      await tick();
    }
    const boxes = elements(root).filter((node) => (node.getAttribute("class") ?? "").split(" ").includes("box"));
    check(
      boxes.map((node) => node.textContent ?? "").join("\n"),
      boxes.flatMap((node) => elements(node)).filter((node) => node.tagName === "BUTTON" && !(node.getAttribute("class") ?? "").includes("link")) as HTMLButtonElement[],
    );
  } finally {
    await unmount(view);
    root.remove();
  }
}

beforeEach(() => {
  vi.clearAllMocks();
  app.job = null;
  archived.on = false;
  paused.on = false;
  stall.why = null;
  freshPipeline.mockImplementation(() => Promise.resolve());
  app.findingRun = null;
  startExtract.mockResolvedValue(null);
});

describe("该先重抽", () => {
  test("grf_008 有旧版算的发现：只给重抽一个按钮，不说没做过风险分析", async () => {
    const patch = { risk: "backfill_required", stale_findings: 44, waiting_upstream: 15, rules_changed: rules, failed: 1, reextract_first: 15 } as const;
    await show(patch, 44, (text, buttons) => {
      expect(text).toContain("先重抽 15 份资料");
      expect(text).toContain("旧版算的");
      expect(text, "说清点一次会做完什么").toContain("点一次会做完这些");
      expect(text).not.toContain("还没做过");
      expect(buttons.map((button) => button.textContent?.trim())).toEqual([t("rules.stale.run")]);
      buttons[0]?.click();
      expect(startExtract).toHaveBeenCalledWith({ stale: true });
      expect(startFindingRun).not.toHaveBeenCalled();
    });
  });

  test("grf_008 概览同样只说重抽", () => {
    const coverage: FindingCoverage = { ...base, risk: "pending", waiting_upstream: 15, rules_changed: rules, reextract_first: 15 };
    for (const high of [0, 44]) {
      const view = overviewFindingsText(stats(coverage, high));
      const text = view.key ? t(view.key, view.vars) : "";
      expect(text).toContain("先重抽");
      expect(text).not.toContain("0 份");
    }
  });
});

describe("重抽以后，或抽取规则没变", () => {
  test("grf_008 旧版算过的写还没按新规则重算，真没算过的才写没做过", async () => {
    await show({ risk: "backfill_required", stale_findings: 44 }, 44, (text, buttons) => {
      expect(text).toContain("还没按新规则重算");
      expect(text).not.toContain("还没做过");
      expect(buttons).toHaveLength(1);
    });
    // 旧版算过、一条都没有的，也不写没做过
    await show({ risk: "backfill_required", rules_changed: rules }, 0, (text) => expect(text).not.toContain("还没做过"));
    await show({ risk: "backfill_required" }, 0, (text, buttons) => {
      expect(text).toContain("还没做过风险分析");
      expect(buttons).toHaveLength(1);
    });
  });

  test("grf_008 重抽以后仍有算不成的：写有几份、给重试，不再叫人重抽", async () => {
    await show({ risk: "pending", failed: 1, stale_findings: 2 }, 3, (text, buttons) => {
      expect(text).toContain("1 项风险分析失败");
      expect(text).not.toMatch(/先重抽|按新规则重抽|全部重算/u);
      expect(buttons.map((button) => button.textContent?.trim())).toEqual([t("findings.run.retry")]);
    });
  });

  test("grf_008 在等图谱：不给按钮，不写 0 份", async () => {
    await show({ risk: "pending", waiting_upstream: 2 }, 3, (text, buttons) => {
      expect(text).toContain("2 份资料在等图谱");
      expect(text).not.toMatch(/(^|[^0-9])0 份/);
      expect(buttons).toHaveLength(0);
    });
  });

  test("grf_008 只剩跨资料的没算：照实写，继续有用", async () => {
    await show({ risk: "pending", shared_pending: true }, 3, (text, buttons) => {
      expect(text).toContain("跨资料的发现");
      expect(text).not.toMatch(/(^|[^0-9])0 份/);
      expect(buttons).toHaveLength(1);
      buttons[0]?.click();
      expect(startFindingRun).toHaveBeenCalled();
    });
  });

  test("grf_008 每种覆盖都至多一步，概览不写 0 份", () => {
    for (const risk of ["current", "pending", "backfill_required", "rules_changed"] as const) {
      for (const pending_documents of [0, 3]) {
        for (const waiting_upstream of [undefined, 2]) {
          for (const failed of [undefined, 1]) {
            for (const reextract_first of [undefined, 15]) {
              for (const shared_pending of [undefined, true]) {
                const coverage: FindingCoverage = { ...base, risk, pending_documents, waiting_upstream, failed, reextract_first, shared_pending };
                if (reextract_first) {
                  expect(findingStep(coverage, true)).toBe("reextract");
                }
                for (const high of [0, 5]) {
                  const view = overviewFindingsText(stats(coverage, high));
                  expect(view.key ? t(view.key, view.vars) : "").not.toMatch(/(^|[^0-9])0 份/);
                }
              }
            }
          }
        }
      }
    }
  });
});

describe("资料还没处理完", () => {
  const queued = { risk: "pending", unfinished: 8 } as const;
  const segment = (id: string, pending: number) => ({ segment: id, state: pending > 0 ? "queued" : "idle", total: 9, done: 0, running: 0, pending, failed: 0 });
  const status = (parse: number, extract: number, graph: number, risk: number) => ({
    caught_up: parse + extract + graph + risk === 0,
    ...(parse + extract + graph + risk > 0 ? { unfinished: parse + extract + graph + risk } : {}),
    // 抽取段另含只剩分类的 3 份：不算没处理完
    segments: [segment("parse", parse), segment("extract", extract + 3), segment("graph", graph), segment("risk", risk)],
  });

  test("grf_008 刚导入、都在排队：写还有几份，不说没有，也不叫人开始分析", async () => {
    await show(queued, 0, (text, buttons) => {
      expect(text).toContain("还有 8 份资料没处理完，现在还不能下结论");
      expect(text).not.toMatch(/没有符合条件|没做过风险分析/u);
      expect(buttons).toHaveLength(0);
    });
    for (const high of [0, 3]) {
      const view = overviewFindingsText(stats({ ...base, ...queued }, high));
      expect(view.lead).toContain("还有 8 份资料没处理完，现在还不能下结论");
      expect(view.key, "没有别的步骤").toBeNull();
      expect(view.counts, "已经算出来的照列").toBe(high > 0);
    }
  });

  test("grf_008 暂停着：写明已暂停，给恢复", async () => {
    paused.on = true;
    await show(queued, 0, (text, buttons) => {
      expect(text).toContain("后台处理已暂停");
      expect(buttons.map((button) => button.textContent?.trim())).toEqual([t("findings.halt.resume")]);
      buttons[0]?.click();
      expect(setAllPaused).toHaveBeenCalledWith(false);
    });
    const view = overviewFindingsText(stats({ ...base, ...queued }, 0), { paused: true });
    expect(view.lead).toContain("后台处理已暂停");
  });

  test("grf_008 份数跟着后台往下减，做完自己换成最后的说法", async () => {
    const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
    for (const page of [Findings, Overview]) {
      let coverage: FindingCoverage = { ...base, ...queued };
      call.mockImplementation((name: string) =>
        Promise.resolve({ ok: true, data: name === "finding.stats" ? stats(coverage, 0) : name === "finding.list" ? { items: [], coverage } : null, notices: [], suggestions: [] }),
      );
      setStatus(status(8, 0, 0, 0));
      const root = document.createElement("div");
      document.body.appendChild(root);
      const view = mount(page, { target: root });
      const settle = async (): Promise<void> => {
        for (let turn = 0; turn < 12; turn += 1) {
          await Promise.resolve();
          await tick();
        }
      };
      try {
        await settle();
        expect(root.textContent).toContain("还有 8 份资料没处理完");
        // 前面几段一起往下做：排着解析的也算，不会先写 2 份、再变多
        for (const [parse, extract, graph, risk] of [[5, 2, 0, 0], [1, 3, 1, 1], [0, 0, 1, 2]] as const) {
          setStatus(status(parse, extract, graph, risk));
          await settle();
          expect(root.textContent).toContain(`还有 ${parse + extract + graph + risk} 份资料没处理完`);
          expect(root.textContent).not.toMatch(/(?<!有)没有发现。|没有符合条件的发现/u);
        }
        coverage = { ...base };
        setStatus(status(0, 0, 0, 0));
        await settle();
        expect(root.textContent).not.toContain("没处理完");
        expect(root.textContent).toMatch(/(?<!有)没有发现。|没有符合条件的发现/u);
      } finally {
        await unmount(view);
        root.remove();
        setStatus(null);
      }
    }
  });

  test("grf_008 沙箱用不了、解析不了的：写明原因，不说做完会自己换", async () => {
    const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
    try {
      setStatus({ caught_up: true, unfinished: 8, segments: [{ ...segment("parse", 0), state: "waiting", waiting: [{ condition: "sandbox_unavailable", count: 8 }] }] });
      await show(queued, 0, (text) => {
        expect(text).toContain("还有 8 份资料没处理完，现在还不能下结论");
        expect(text).toContain(t("pipeline.wait.sandbox_unavailable", { count: "8" }));
        expect(text).not.toContain("自己换成新结果");
      });
    } finally {
      setStatus(null);
    }
  });

  // 照表的几行：核心给的样子、列出的缘由、这一行在发现页与概览上认得出的字
  const NONE = /(?<!有)没有(?:符合条件的)?发现|没有匹配/u;
  const HALF = "有资料没读成、没读全或还不支持，结果不全。";
  /** 概览不带筛选；发现页与导出可能带着，说法带没带都对。 */
  const WHOLE = `读到的资料里没有发现；${HALF}`;
  const NO_MATCH = `读到的资料里没有符合条件的发现；${HALF}`;
  /** 先核该有的那一整句正好一处、别的整句没有，再把整句去掉：剩下的字里不许再说没有。 */
  function noNone(text: string, whole = ""): void {
    let rest = text;
    for (const sentence of [WHOLE, NO_MATCH]) {
      expect(text.split(sentence).length - 1, `${sentence}\n${text}`).toBe(sentence === whole ? 1 : 0);
      rest = rest.replaceAll(sentence, "");
    }
    expect(rest).not.toMatch(NONE);
    expect(rest).not.toContain("读到的资料里");
  }
  const TABLE = [
    ["删掉的还在清理", { risk: "pending", cleaning: true }, "cleaning", "删掉的资料还在清理", "删掉的资料还在清理"],
    ["抽取规则变了", { risk: "pending", reextract_first: 2 }, "reextract", "先重抽", "先重抽"],
    ["正在重抽", { risk: "pending", reextracting: 2 }, "reextract", "正在重抽", "正在重抽"],
    ["风险规则变了", { risk: "rules_changed", stale_findings: 3, rules_changed: rules }, "rules_changed", "全部重算", "规则已更新"],
    ["要回填", { risk: "backfill_required" }, "backfill_required", "开始风险分析", "还没做过风险分析"],
    ["被上游挡住", { risk: "pending", waiting_upstream: 3, upstream_failed: { extract: 1, graph: 0 } }, "blocked", "抽取失败", "抽取失败"],
    ["有分析失败的", { risk: "pending", failed: 1 }, "failed", "重试失败的", "分析失败"],
    ["一份都没读成", { risk: "current", not_read: { total: 1, parse_failed: 1, nothing_read: true } }, "nothing_read", "一份资料都没读成", "一份资料都没读成"],
    ["有一份没读成", { risk: "current", not_read: { total: 1, parse_failed: 1 } }, "partly_read", HALF, HALF],
    ["有一份不支持", { risk: "current", not_read: { total: 0, unsupported: 1 } }, "partly_read", HALF, HALF],
  ] as const;
  async function both(patch: object, check: (text: string, page: typeof Findings | typeof Overview) => void, high = 0): Promise<void> {
    const coverage = { ...base, ...patch } as FindingCoverage;
    call.mockImplementation((command: string) =>
      Promise.resolve({ ok: true, data: command === "finding.stats" ? stats(coverage, high) : command === "finding.list" ? { items: [], coverage } : null, notices: [], suggestions: [] }),
    );
    for (const page of [Findings, Overview]) {
      const root = document.createElement("div");
      document.body.appendChild(root);
      const view = mount(page, { target: root });
      try {
        for (let turn = 0; turn < 12; turn += 1) {
          await Promise.resolve();
          await tick();
        }
        check(root.textContent ?? "", page);
      } finally {
        await unmount(view);
        root.remove();
      }
    }
  }
  for (const [name, patch, caveat, onFindings, onOverview] of TABLE) {
    test(`grf_008 照表：只有${name}`, async () => {
      await both({ ...patch, caveats: [caveat] }, (text, page) => {
        expect(text).toContain(page === Findings ? onFindings : onOverview);
        noNone(text, caveat !== "partly_read" ? "" : page === Findings ? NO_MATCH : WHOLE);
        expect(text).not.toContain("没处理完");
      });
    });
    test(`grf_008 照表：还有没处理完的，同时${name}，两句都写`, async () => {
      await both({ ...patch, risk: patch.risk === "current" ? "pending" : patch.risk, unfinished: 8, caveats: ["unfinished", caveat] }, (text, page) => {
        const said = text.indexOf("还有 8 份资料没处理完，现在还不能下结论");
        expect(said).toBeGreaterThanOrEqual(0);
        noNone(text);
        expect(text).toContain(page === Findings ? onFindings : onOverview);
      });
    });
  }

  // 第 5 行（没读成、不支持）不跟着步骤走：和第 1、2、4 行哪一行同时有都要写，有没有算出过发现都一样
  const UNREAD_ROWS = TABLE.filter(([, , caveat]) => caveat === "nothing_read" || caveat === "partly_read");
  const OTHER_ROWS = [["没处理完", { risk: "pending", unfinished: 8 }, "unfinished", "还有 8 份资料没处理完", "还有 8 份资料没处理完"], ...TABLE.filter(([, , caveat]) => caveat !== "nothing_read" && caveat !== "partly_read")] as const;
  for (const [unread, hint, last, onFindings, onOverview] of UNREAD_ROWS) {
    for (const [name, patch, first, stepOnFindings, stepOnOverview] of OTHER_ROWS) {
      for (const high of [0, 3]) {
        test(`grf_008 照表：${unread}，同时${name}，${high > 0 ? "算出过发现" : "没有发现"}，两行都写`, async () => {
          await both(
            { ...patch, not_read: "not_read" in hint ? hint.not_read : undefined, caveats: [first, last] },
            (text, page) => {
              // 已经算出过发现时，这两步的说法不一样
              const found = high > 0 && (first === "backfill_required" || (first === "failed" && page === Overview));
              const other = found ? (page === Findings ? "全部重算" : "还没分析完") : page === Findings ? stepOnFindings : stepOnOverview;
              expect(text).toContain(other);
              const said = page === Findings ? onFindings : high > 0 ? t("overview.findings.partial.unread") : onOverview;
              expect(text).toContain(said);
              noNone(text);
              if (page === Overview) {
                expect(text.indexOf(other), "接在后面").toBeLessThan(text.indexOf(said));
              }
            },
            high,
          );
        });
      }
    }
  }

  test("grf_008 照表：只差读不了的，而发现只是不符合筛选：空列表说没有符合条件的，概览只写结果不全", async () => {
    await both({ risk: "current", not_read: { total: 1, parse_failed: 1 }, caveats: ["partly_read"] }, (text, page) => {
      expect(text).toContain(HALF);
      noNone(text, page === Findings ? NO_MATCH : "");
    }, 3);
  });

  test("grf_008 照表：发现页有条目、又有没读成的：写结果不全那半句", async () => {
    const coverage = { ...base, not_read: { total: 1, parse_failed: 1 }, caveats: ["partly_read"] } as FindingCoverage;
    const item = {
      id: "fnd_1", type: "password_reuse", subkind: "same_password", rule: "r", title: "虚构标题", severity: "high", score: 1, confidence: 0.9, band: "high",
      state: "new", subject: { kind: "project" }, evidence_count: 1, document_count: 1, impact_count: 0, first_seen: { time: "2026-12-20T00:00:00Z" }, last_seen: { time: "2026-12-20T00:00:00Z" }, model_only: false, stale: false,
    };
    call.mockImplementation((command: string) =>
      Promise.resolve({ ok: true, data: command === "finding.stats" ? stats(coverage, 1) : { items: [item], coverage }, notices: [], suggestions: [] }),
    );
    const root = document.createElement("div");
    document.body.appendChild(root);
    const view = mount(Findings, { target: root });
    try {
      for (let turn = 0; turn < 12; turn += 1) {
        await Promise.resolve();
        await tick();
      }
      const text = root.textContent ?? "";
      expect(text).toContain("虚构标题");
      expect(text.split(HALF).length - 1, "正好一处").toBe(1);
      noNone(text);
    } finally {
      await unmount(view);
      root.remove();
    }
  });

  test("grf_008 照表：六行都没有才说没有", async () => {
    await both({ risk: "current", caveats: [] }, (text) => expect(text).toMatch(NONE));
  });

  test("grf_008 删掉的还在清理：暂停着照样说暂停，清完自己换成最后的说法", async () => {
    const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
    paused.on = true;
    await both({ risk: "pending", cleaning: true, caveats: ["cleaning"] }, (text) => {
      expect(text).toContain("删掉的资料还在清理，结果可能还会变");
      expect(text).toContain("后台处理已暂停");
    });
    paused.on = false;
    for (const page of [Findings, Overview]) {
      let coverage: FindingCoverage = { ...base, risk: "pending", cleaning: true, caveats: ["cleaning"] };
      call.mockImplementation((command: string) =>
        Promise.resolve({ ok: true, data: command === "finding.stats" ? stats(coverage, 0) : command === "finding.list" ? { items: [], coverage } : null, notices: [], suggestions: [] }),
      );
      setStatus({ ...status(0, 0, 0, 0), cleaning: true });
      const root = document.createElement("div");
      document.body.appendChild(root);
      const view = mount(page, { target: root });
      const settle = async (): Promise<void> => {
        for (let turn = 0; turn < 12; turn += 1) {
          await Promise.resolve();
          await tick();
        }
      };
      try {
        await settle();
        expect(root.textContent).toContain("还在清理");
        expect(root.textContent).not.toMatch(NONE);
        coverage = { ...base, caveats: [] };
        setStatus(status(0, 0, 0, 0));
        await settle();
        expect(root.textContent).not.toContain("还在清理");
        expect(root.textContent).toMatch(NONE);
      } finally {
        await unmount(view);
        root.remove();
        setStatus(null);
      }
    }
  });

  test("grf_008 手里的结果是旧的：空列表不说没有", () => {
    expect(emptyText({ ...base, caveats: [] }, null, "unread")).not.toMatch(NONE);
    const text = emptyText({ ...base, risk: "pending", unfinished: 8, unfinished_sandbox: 3, caveats: ["unfinished", "sandbox_unavailable", "nothing_read"] }, 5, "new");
    expect(text, "用状态里现在的份数").toContain("还有 5 份资料没处理完");
    expect(text).toContain(t("pipeline.wait.sandbox_unavailable", { count: "3" }));
    expect(text).toContain("一份资料都没读成");
  });

  test("grf_008 归档项目不写还有几份，也不说没有", () => {
    const view = overviewFindingsText(stats({ ...base, risk: "pending", caveats: ["archived"] }, 0), { archived: true });
    expect(view.lead).toBeUndefined();
    expect(t(view.key!, view.vars)).toContain("已归档");
  });

  test("grf_008 导出回执分得清是哪一种空", () => {
    for (const items of [0, 3]) {
      const text = exportCaveat({ items, risk: "pending", unfinished: 8, unfinished_sandbox: 8, cleaning: true, caveats: ["unfinished", "cleaning", "sandbox_unavailable", "nothing_read"] });
      for (const said of ["还有 8 份资料没处理完，现在还不能下结论", "沙箱不可用", "还在清理", "一份资料都没读成"]) {
        expect(text).toContain(said);
      }
      for (const caveat of ["archived", "cleaning", "rules_changed", "backfill_required", "behind", "nothing_read"] as const) {
        const one = exportCaveat({ items, risk: "pending", caveats: [caveat] });
        expect(one, caveat).not.toBe("");
        expect(one, caveat).not.toMatch(NONE);
      }
    }
    expect(exportCaveat({ items: 0, risk: "current", caveats: ["partly_read"] })).toBe(NO_MATCH);
    expect(exportCaveat({ items: 3, risk: "current", caveats: ["partly_read"] })).toBe(HALF);
    for (const items of [0, 3]) {
      const text = exportCaveat({ items, risk: "pending", unfinished: 8, caveats: ["unfinished", "partly_read"] });
      expect(text).toContain(HALF);
      noNone(text);
    }
    expect(exportCaveat({ items: 0, risk: "current", caveats: [] })).toMatch(NONE);
    expect(exportCaveat({ items: 3, risk: "current", caveats: [] })).toBe("");
  });
});

describe("不会自己好的，与先配模型", () => {
  test("grf_008 抽取失败的不说在等图谱整理完，给出去哪里看", async () => {
    await show({ risk: "pending", waiting_upstream: 3, upstream_failed: { extract: 1, graph: 0 } }, 3, (text) => {
      expect(text).toContain("1 份资料抽取失败");
      expect(text).not.toContain("整理完");
      expect(text).not.toContain("图谱没处理成功");
      expect(text).toContain(t("findings.coverage.blocked.open"));
    });
  });

  test("grf_008 只有一部分资料规则变了：只说那几份，风险失败照样写出来", async () => {
    await show({ reextract_first: 2, failed: 1 }, 40, (text, buttons) => {
      expect(text).toContain("有 2 份资料的抽取规则变过");
      expect(text).toContain("1 项风险分析失败");
      expect(buttons.map((button) => button.textContent?.trim())).toEqual([t("rules.stale.run")]);
    });
  });

  test("llm_006 旧判断没有模型重判：主要按钮是去配模型，不同时说点一次会做完", async () => {
    const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
    setStatus({ caught_up: true, segments: [], reextract: { rules_changed: 15, missing_model_terms: 0, waiting_risk: 0, judgements_at_risk: true } });
    try {
      await show({ risk: "backfill_required", reextract_first: 15 }, 44, (text, buttons) => {
        expect(text).toContain("先配好模型并测试，再重抽");
        expect(text).toContain("extract status --outdated-judgements");
        expect(text).not.toContain("点一次会做完这些");
        expect(buttons.map((button) => button.textContent?.trim())).toEqual([t("reextract.hold.models")]);
        buttons[0]?.click();
        expect(navigate).toHaveBeenCalledWith({ page: "settings", section: "models" });
        expect(startExtract).not.toHaveBeenCalled();
      });
    } finally {
      setStatus(null);
    }
  });
});

describe("点了重抽以后", () => {
  const old = { risk: "pending", stale_findings: 44, waiting_upstream: 15, rules_changed: rules, reextract_first: 15 } as const;

  // 真实的次序：一点下去资料就排进队，核心的“规则变过”份数归零，改报“正在重抽”，风险规则变没变照旧报。
  const queued = { risk: "rules_changed", stale_findings: 44, rules_changed: rules, reextracting: 15 } as const;

  test("grf_008 资料排进队以后仍是重抽这一步，不改口叫人全部重算", async () => {
    await show(queued, 44, (text, buttons) => {
      expect(text).toContain("正在重抽，还差 15 份资料");
      expect(text).not.toContain("全部重算");
      expect(buttons).toHaveLength(0);
    });
    const view = overviewFindingsText(stats({ ...base, ...queued }, 44));
    expect(view.key ? t(view.key, view.vars) : "").toContain("正在重抽");
  });

  test("grf_008 本窗口正在重抽，覆盖还是点之前读的：以正在跑的为准", async () => {
    app.job = { kind: "extract", projectId: "project" };
    for (const patch of [old, { risk: "backfill_required", stale_findings: 44 }, {}] as const) {
      await show(patch, 44, (text, buttons) => {
        expect(text).toContain("正在重抽");
        expect(buttons).toHaveLength(0);
      });
    }
    expect(overviewFindingsText(stats({ ...base }, 44), { extracting: true }).key).toBe("overview.findings.partial.reextracting");
  });

  test("grf_008 后台一做完就自己换成新结果，提示、旧规则标记与过时的回执一起消失", async () => {
    const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
    const status = (state: string, extra: object = {}) => ({ caught_up: state === "idle", segments: [{ segment: "risk", state, total: 15, done: 15, running: 0, pending: 0, failed: 0 }], ...extra });
    app.findingRun = { projectId: "project", ok: true, text: "15 份资料的抽取规则变过，要先重抽", stamp: 1, reextract: true };
    let coverage: FindingCoverage = { ...base, ...old };
    let items: unknown[] = [];
    call.mockImplementation((name: string) =>
      Promise.resolve({ ok: true, data: name === "finding.stats" ? stats(coverage, items.length) : { items, coverage }, notices: [], suggestions: [] }),
    );
    const row = (stale: boolean) => ({
      id: "fnd_1", type: "password_reuse", subkind: "same_password", rule: "r", title: "虚构标题", severity: "high", score: 1, confidence: 0.9, band: "high",
      state: "new", subject: { kind: "project" }, evidence_count: 1, document_count: 1, impact_count: 0, first_seen: { time: "2026-12-20T00:00:00Z" }, last_seen: { time: "2026-12-20T00:00:00Z" }, model_only: false, stale,
    });
    items = [row(true)];
    setStatus(status("waiting", { reextract: { rules_changed: 15, missing_model_terms: 0, waiting_risk: 15 } }));
    const root = document.createElement("div");
    document.body.appendChild(root);
    const view = mount(Findings, { target: root });
    const settle = async (): Promise<void> => {
      for (let turn = 0; turn < 12; turn += 1) {
        await Promise.resolve();
        await tick();
      }
    };
    try {
      await settle();
      expect(root.textContent).toContain("先重抽 15 份资料");
      expect(root.textContent).toContain(t("findings.tag.stale"));
      // 正在做：不跟着每一批重读
      setStatus(status("running"));
      await settle();
      const reads = call.mock.calls.length;
      setStatus({ ...status("running"), segments: [{ ...status("running").segments[0], done: 9 }] });
      await settle();
      expect(call.mock.calls.length).toBe(reads);
      coverage = { ...base };
      items = [row(false)];
      setStatus(status("idle"));
      await settle();
      expect(root.textContent).not.toContain("重抽");
      expect(root.textContent).not.toContain(t("findings.tag.stale"));
      expect(root.textContent).toContain("虚构标题");
    } finally {
      await unmount(view);
      root.remove();
      setStatus(null);
    }
  });

  test("grf_008 重读还在途时正好做完：回来后再读一轮，页面最后是新结果", async () => {
    const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
    const status = (state: string, extra: object = {}) => ({ caught_up: state === "idle", segments: [{ segment: "risk", state, total: 15, done: 15, running: 0, pending: 0, failed: 0 }], ...extra });
    let coverage: FindingCoverage = { ...base, ...old };
    let high = 44;
    let held: (() => void)[] | null = null;
    call.mockImplementation((name: string) => {
      // 结果在发出的那一刻就定了：在途的那次读到的是做完之前的
      const reply = { ok: true, data: name === "finding.stats" ? stats(coverage, high) : { items: [], coverage }, notices: [], suggestions: [] };
      return held ? new Promise((resolve) => held!.push(() => resolve(reply))) : Promise.resolve(reply);
    });
    setStatus(status("waiting", { reextract: { rules_changed: 15, missing_model_terms: 0, waiting_risk: 15 } }));
    const root = document.createElement("div");
    document.body.appendChild(root);
    const view = mount(Findings, { target: root });
    const settle = async (): Promise<void> => {
      for (let turn = 0; turn < 12; turn += 1) {
        await Promise.resolve();
        await tick();
      }
    };
    try {
      await settle();
      expect(root.textContent).toContain("先重抽 15 份资料");
      // 切回窗口引起的一轮重读还没回来
      held = [];
      window.dispatchEvent(new Event("focus"));
      await settle();
      expect(held.length).toBeGreaterThan(0);
      // 这时后台做完了
      coverage = { ...base };
      high = 45;
      setStatus(status("idle"));
      await settle();
      const late = held;
      held = null;
      for (const go of late) {
        go();
      }
      await settle();
      expect(root.textContent).not.toContain("重抽");
    } finally {
      await unmount(view);
      root.remove();
      setStatus(null);
    }
  });

  /** 一次重抽的全程，照核心报的样子：图谱放慢，第二批隔了三次多刷新才发布，中间风险段还停过一阵。单位是秒。 */
  function upgrade(at: number): { status: unknown; coverage: FindingCoverage; done: boolean } {
    const total = 15;
    const extracting = at < 9 ? Math.max(1, Math.ceil(total * (1 - at / 9))) : 0;
    const published = at < 14 ? 0 : at < 32 ? 8 : total;
    const analysed = at < 14 ? 0 : at < 32 ? Math.min(8, Math.floor(at - 14)) : Math.min(total, 8 + Math.floor(at - 32));
    const [unpublished, pending] = [total - published, published - analysed];
    const change = unpublished > 0 ? { recalculating: false, documents: unpublished } : { recalculating: true, documents: 0 };
    const done = analysed === total;
    const segment = (name: string, state: string, count: number, waiting = 0) => ({
      segment: name, state, total, done: 0, running: 0, pending: count, failed: 0, waiting: waiting > 0 ? [{ condition: "rules_changed", count: waiting }] : [],
    });
    return {
      done,
      status: {
        caught_up: done,
        ...(extracting > 0 ? { reextract: { rules_changed: 0, missing_model_terms: 0, waiting_risk: 0, reextracting: extracting } } : {}),
        segments: [
          segment("extract", extracting > 0 ? "queued" : "idle", extracting),
          segment("graph", extracting === 0 && unpublished > 0 ? "queued" : "idle", extracting === 0 ? unpublished : 0),
          segment("risk", pending > 0 ? "queued" : unpublished > 0 ? "waiting" : "idle", pending, unpublished),
        ],
      },
      coverage: {
        ...base,
        stale_findings: done ? 0 : 44,
        pending_documents: pending,
        risk: done ? "current" : pending > 0 ? "pending" : "rules_changed",
        ...(done ? {} : { rules_changed: change }),
        ...(extracting > 0 ? { reextracting: extracting } : {}),
      },
    };
  }

  for (const [name, page] of [["发现页", Findings], ["概览", Overview]] as const) {
    test(`grf_008 从点重抽到风险全算完，${name}一次都不说要点了才开始`, async () => {
      const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
      vi.useFakeTimers();
      let now = 0;
      const later = async <T>(ms: number, value: T): Promise<T> => {
        await new Promise((resolve) => setTimeout(resolve, ms));
        return value;
      };
      // 结果按发出那一刻的算，隔一会儿才回来：手里的总比核心旧一点
      call.mockImplementation((command: string) => {
        const { coverage } = upgrade(now);
        const data = command === "finding.stats" ? stats(coverage, 44) : command === "finding.list" ? { items: [], coverage } : null;
        return later(700, { ok: true, data, notices: [], suggestions: [] });
      });
      const refresh = async (): Promise<void> => {
        setStatus(await later(300, upgrade(now).status));
      };
      freshPipeline.mockImplementation(refresh);
      app.job = { kind: "extract", projectId: "project" };
      setStatus(upgrade(0).status);
      const root = document.createElement("div");
      document.body.appendChild(root);
      const view = mount(page, { target: root });
      const said: string[] = [];
      let last: string | null = null;
      let left = Infinity;
      const step = async (): Promise<void> => {
        await vi.advanceTimersByTimeAsync(100);
        await tick();
        now += 0.1;
        const text = (root.textContent ?? "").replace(/\s+/gu, " ");
        const line = /[^。 ]*(?:正在|还差|还剩|还有 \d|要你点了|全部重算|还没按新规则|还没分析完)[^。]*/u.exec(text)?.[0] ?? "";
        if (last !== line) {
          last = line;
          said.push(`${now.toFixed(1)} 秒：${line}`);
        }
        const count = Number(/(?:还差|还剩) (\d+) 份资料[^。]*。/u.exec(text)?.[1] ?? Number.NaN);
        const phase = text.includes("正在重抽") ? 100 : 0;
        if (!Number.isNaN(count)) {
          expect(count + phase, `份数只减不增\n${said.join("\n")}`).toBeLessThanOrEqual(left);
          left = count + phase;
        }
        expect(text, said.join("\n")).not.toMatch(/要你点了才开始|全部重算|还没按新规则重算|重算还没做完|继续风险分析/u);
        if (now > 1.5 && !upgrade(now).done) {
          expect(text, `${now.toFixed(1)} 秒没说正在做\n${said.join("\n")}`).toMatch(/正在(?:重抽|处理资料|更新风险)/u);
        }
      };
      try {
        for (let tenth = 0; tenth < 550; tenth += 1) {
          if (tenth % 50 === 49) {
            void refresh();
          }
          if (tenth === 160) {
            app.job = null;
          }
          await step();
        }
        expect(root.textContent, "做完自己换成新结果").not.toMatch(/正在(?:重抽|处理资料|更新风险)|还没分析完/u);
      } finally {
        await unmount(view);
        root.remove();
        setStatus(null);
        vi.useRealTimers();
      }
    });
  }

  test("grf_008 重抽比一次刷新还快：结束时手里的状态与覆盖都是点之前的，换成新的之前不露旧话", async () => {
    const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
    const status = (graph: number, unplanned: number) => ({
      caught_up: false,
      segments: [
        { segment: "graph", state: graph > 0 ? "queued" : "idle", total: 9, done: 0, running: 0, pending: graph, failed: 0 },
        { segment: "risk", state: "waiting", total: 9, done: 0, running: 0, pending: 0, failed: 0, waiting: [{ condition: "rules_changed", count: unplanned }] },
      ],
    });
    const coverage: FindingCoverage = { ...base, risk: "rules_changed", stale_findings: 44, rules_changed: { recalculating: false, documents: 9 } };
    call.mockImplementation((name: string) =>
      Promise.resolve({ ok: true, data: name === "finding.stats" ? stats(coverage, 44) : { items: [], coverage }, notices: [], suggestions: [] }),
    );
    let answer: (() => void) | null = null;
    freshPipeline.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          answer = () => {
            setStatus(status(9, 9));
            resolve();
          };
        }),
    );
    app.job = { kind: "extract", projectId: "project" };
    setStatus(status(0, 9));
    const root = document.createElement("div");
    document.body.appendChild(root);
    const view = mount(Findings, { target: root });
    const settle = async (): Promise<void> => {
      for (let turn = 0; turn < 12; turn += 1) {
        await Promise.resolve();
        await tick();
      }
    };
    try {
      await settle();
      const before = call.mock.calls.length;
      app.job = null;
      await settle();
      expect(root.textContent, "新状态还没取到").toContain("正在读新结果");
      expect(root.textContent).not.toContain("全部重算");
      answer!();
      await settle();
      expect(root.textContent).toContain("还剩 9 份资料");
      expect(root.textContent).not.toContain("全部重算");
      expect(call.mock.calls.length, "结束后重读一次").toBeGreaterThan(before);
    } finally {
      await unmount(view);
      root.remove();
      setStatus(null);
    }
  });

  for (const [name, page] of [["发现页", Findings], ["概览", Overview]] as const) {
    test(`grf_008 重抽一结束，${name}不再闪出已经点过的那句`, async () => {
      const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
      const segment = (id: string, pending: number) => ({ segment: id, state: pending > 0 ? "queued" : "idle", total: 9, done: 0, running: 0, pending, failed: 0 });
      let coverage: FindingCoverage = { ...base, risk: "backfill_required", stale_findings: 44, reextract_first: 15 };
      let held: (() => void)[] | null = null;
      call.mockImplementation(async (command: string) => {
        if (held) {
          await new Promise<void>((resolve) => held?.push(resolve));
        }
        return { ok: true, data: command === "finding.stats" ? stats(coverage, 44) : command === "finding.list" ? { items: [], coverage } : null, notices: [], suggestions: [] };
      });
      app.job = { kind: "extract", projectId: "project" };
      setStatus({ caught_up: false, segments: [segment("graph", 9), segment("risk", 0)] });
      const root = document.createElement("div");
      document.body.appendChild(root);
      const view = mount(page, { target: root });
      const settle = async (): Promise<void> => {
        for (let turn = 0; turn < 12; turn += 1) {
          await Promise.resolve();
          await tick();
        }
      };
      try {
        await settle();
        expect(root.textContent).toContain("正在重抽");
        held = [];
        app.job = null;
        await settle();
        expect(held.length, "正在读新结果").toBeGreaterThan(0);
        expect(root.textContent, "手里还是点之前的覆盖").not.toMatch(/先重抽|按新规则重抽/u);
        expect(root.textContent).toMatch(/正在(?:更新风险|处理资料)|还剩 9 份/u);
        // 读回来仍说要重抽（例如中途停了）：照常再给
        const late = held;
        held = null;
        late.forEach((go) => go());
        await settle();
        expect(root.textContent).toMatch(/先重抽|按新规则重抽/u);
        coverage = { ...base };
        app.job = { kind: "extract", projectId: "project" };
        await settle();
        app.job = null;
        setStatus({ caught_up: true, segments: [segment("graph", 0), segment("risk", 0)] });
        await settle();
        expect(root.textContent).not.toContain("重抽");
      } finally {
        await unmount(view);
        root.remove();
        setStatus(null);
      }
    });
  }

  // 重抽一结束，手里的就是旧的；在那以后才开始的一趟读成功了才算新的。三种起始、五种读法，两页都走，每 0.1 秒看一次。
  const OLD_STEPS = /先重抽|按新规则重抽|正在重抽|重试失败的|风险分析失败|全部重算|还没按新规则|开始风险分析|还没做过/u;
  type Mode = "ok" | "bad" | "slow" | "slow-bad";
  interface Walk {
    text: () => string;
    /** 走这么久，每 0.1 秒看一次：不许有旧的步骤，要写 `says`。 */
    pass: (ms: number, says: RegExp) => Promise<void>;
    mode: (next: Mode) => void;
    end: () => void;
    click: () => void;
    background: (left: number) => void;
  }
  const UNREAD = /结果没读到/u;
  const READING = /正在读新结果/u;
  const FRESH = /没有符合条件的发现|没有发现/u;

  async function walk(page: typeof Findings | typeof Overview, before: Partial<FindingCoverage>, steps: (at: Walk) => Promise<void>): Promise<void> {
    const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
    vi.useFakeTimers();
    let coverage: FindingCoverage = { ...base, risk: "failed" in before ? "pending" : "backfill_required", ...before };
    let mode: Mode = "ok";
    app.findingRun = { projectId: "project", ok: true, text: t("findings.run.reextract", { count: "15" }), stamp: 1, reextract: true };
    call.mockImplementation(async (name: string) => {
      // 读到什么在发出的那一刻就定了
      const data = name === "finding.stats" ? stats(coverage, 0) : name === "finding.list" ? { items: [], coverage } : null;
      const bad = mode === "bad" || mode === "slow-bad";
      if (mode === "slow" || mode === "slow-bad") {
        await new Promise((resolve) => setTimeout(resolve, 2000));
      }
      return bad ? { ok: false, error: { code: "busy", message: "项目库正忙" }, notices: [], suggestions: [] } : { ok: true, data, notices: [], suggestions: [] };
    });
    const segment = (id: string, pending: number) => ({ segment: id, state: pending > 0 ? "queued" : "idle", total: 99, done: 99 - pending, running: 0, pending, failed: 0 });
    const background = (left: number): void => setStatus({ caught_up: left === 0, segments: [segment("graph", left), segment("risk", 0)] });
    background(0);
    app.job = { kind: "extract", projectId: "project" };
    const root = document.createElement("div");
    document.body.appendChild(root);
    const view = mount(page, { target: root });
    const text = (): string => root.textContent ?? "";
    const reread = (): HTMLElement | undefined => elements(root).find((node) => node.tagName === "BUTTON" && node.textContent?.trim() === t("findings.halt.reread"));
    try {
      await vi.advanceTimersByTimeAsync(100);
      await tick();
      expect(text()).toContain("正在重抽");
      await steps({
        text,
        async pass(ms, says) {
          for (let at = 0; at < ms; at += 100) {
            await vi.advanceTimersByTimeAsync(100);
            await tick();
            expect(text(), `${at + 100} 毫秒`).not.toMatch(OLD_STEPS);
            expect(text(), `${at + 100} 毫秒`).toMatch(says);
            expect(reread() !== undefined, "写了没读到才给重新读取，写了就一定给").toBe(UNREAD.test(text()));
          }
        },
        mode: (next) => (mode = next),
        end() {
          coverage = { ...base };
          app.job = null;
        },
        click: () => reread()!.click(),
        background,
      });
    } finally {
      await unmount(view);
      root.remove();
      setStatus(null);
      vi.useRealTimers();
    }
  }

  const READS: [string, (at: Walk) => Promise<void>][] = [
    ["头一趟读得慢", async (at) => {
      at.mode("slow");
      at.end();
      await at.pass(1900, READING);
      await at.pass(500, /./u);
      await at.pass(300, FRESH);
    }],
    ["头一趟没读到，自动再试读得慢", async (at) => {
      at.mode("bad");
      at.end();
      await at.pass(4000, READING);
      at.mode("slow");
      await at.pass(2500, READING);
      await at.pass(1000, /./u);
      await at.pass(300, FRESH);
    }],
    ["点重新读取，读得慢", async (at) => {
      at.mode("bad");
      at.end();
      await at.pass(4800, READING);
      await at.pass(500, /./u);
      await at.pass(1000, UNREAD);
      at.mode("slow");
      at.click();
      await at.pass(1900, READING);
      await at.pass(500, /./u);
      await at.pass(300, FRESH);
    }],
    ["点重新读取，又没读到", async (at) => {
      at.mode("bad");
      at.end();
      await at.pass(5500, /./u);
      await at.pass(500, UNREAD);
      at.mode("slow-bad");
      at.click();
      // 两趟各 2 秒，中间等 5 秒
      await at.pass(8500, READING);
      await at.pass(1000, /./u);
      await at.pass(1000, UNREAD);
    }],
    ["后台又往前走了一步，又没读到", async (at) => {
      at.mode("bad");
      at.end();
      await at.pass(5500, /./u);
      await at.pass(500, UNREAD);
      at.mode("slow-bad");
      // 图谱排上了 7 份：真有活，写还剩几份
      at.background(7);
      await at.pass(1500, /还剩 7 份资料/u);
      at.background(0);
      await at.pass(300, READING);
      await at.pass(12_000, /正在读新结果|结果没读到/u);
      await at.pass(1000, UNREAD);
    }],
    ["结束以前发出、结束以后才回来的不算", async (at) => {
      at.mode("slow");
      at.background(7);
      await vi.advanceTimersByTimeAsync(300);
      at.background(0);
      await vi.advanceTimersByTimeAsync(300);
      at.end();
      at.mode("bad");
      await at.pass(4000, READING);
      await at.pass(3500, /./u);
      await at.pass(1000, UNREAD);
    }],
  ];
  for (const [name, page] of [["发现页", Findings], ["概览", Overview]] as const) {
    for (const [held, before] of [["还没重抽", { reextract_first: 15 }], ["正在重抽", { reextracting: 15 }], ["有失败的", { failed: 2 }]] as const) {
      for (const [read, steps] of READS) {
        test(`grf_008 重抽结束后手里的是旧的：${name}，手里是${held}，${read}`, async () => {
          await walk(page, before, steps);
        });
      }
    }

    test(`grf_008 从没读到过：${name}正在重抽时只写正在重抽，没读到时给重新读取`, async () => {
      const broken = { ok: false, error: { code: "busy", message: "项目库正忙" }, notices: [], suggestions: [] };
      call.mockImplementation(() => Promise.resolve(broken));
      app.job = { kind: "extract", projectId: "project" };
      const root = document.createElement("div");
      document.body.appendChild(root);
      vi.useFakeTimers();
      const view = mount(page, { target: root });
      try {
        await vi.advanceTimersByTimeAsync(100);
        await tick();
        expect(root.textContent).toContain("正在重抽");
        expect(root.textContent).not.toMatch(UNREAD);
        app.job = null;
        await vi.advanceTimersByTimeAsync(6000);
        await tick();
        expect(root.textContent).toContain(t("findings.halt.unread.none"));
        expect(root.textContent).toContain(t("findings.halt.reread"));
        expect(root.textContent).not.toContain("正在重抽");
      } finally {
        await unmount(view);
        root.remove();
        vi.useRealTimers();
      }
    });
  }

  for (const late of ["读到了", "没读到"] as const) {
    test(`grf_008 概览：早发的读在新读之后才回来（${late}），不盖掉新的`, async () => {
      vi.useFakeTimers();
      let coverage: FindingCoverage = { ...base, risk: "backfill_required", stale_findings: 44, reextracting: 1 };
      let high = 44;
      let first = true;
      call.mockImplementation(async (name: string) => {
        const data = name === "finding.stats" ? stats(coverage, high) : null;
        if (name === "finding.stats" && first) {
          first = false;
          await new Promise((resolve) => setTimeout(resolve, 3000));
          if (late === "没读到") {
            return { ok: false, error: { code: "busy", message: "项目库正忙" }, notices: [], suggestions: [] };
          }
        }
        return { ok: true, data, notices: [], suggestions: [] };
      });
      app.job = { kind: "extract", projectId: "project" };
      const root = document.createElement("div");
      document.body.appendChild(root);
      const view = mount(Overview, { target: root });
      const pass = async (ms: number): Promise<void> => {
        await vi.advanceTimersByTimeAsync(ms);
        await tick();
      };
      const high7 = (): boolean => elements(root).some((node) => node.tagName === "BUTTON" && /高\s*7$/u.test(node.textContent?.trim() ?? ""));
      try {
        await pass(50);
        coverage = { ...base };
        high = 7;
        app.job = null;
        await pass(500);
        expect(high7(), "新读到的").toBe(true);
        await pass(4000);
        expect(first, "头一趟读是慢的那次").toBe(false);
        expect(high7(), "早发的回来以后").toBe(true);
        expect(root.textContent).not.toMatch(/结果没读到|正在读新结果|重抽/u);
      } finally {
        await unmount(view);
        root.remove();
        vi.useRealTimers();
      }
    });
  }

  test("grf_008 打开就没读到、手里什么都没有：不说回执里的旧步骤，给重新读取，读到了换成新的", async () => {
    app.findingRun = { projectId: "project", ok: true, text: t("findings.run.reextract", { count: "15" }), stamp: 1, reextract: true };
    let broken = true;
    call.mockImplementation((name: string) =>
      Promise.resolve(
        broken
          ? { ok: false, error: { code: "busy", message: "项目库正忙" }, notices: [], suggestions: [] }
          : { ok: true, data: name === "finding.stats" ? stats(base, 0) : name === "finding.list" ? { items: [], coverage: base } : null, notices: [], suggestions: [] },
      ),
    );
    const root = document.createElement("div");
    document.body.appendChild(root);
    const view = mount(Findings, { target: root });
    const settle = async (): Promise<void> => {
      for (let turn = 0; turn < 12; turn += 1) {
        await Promise.resolve();
        await tick();
      }
    };
    try {
      await settle();
      expect(root.textContent).toContain(t("findings.halt.unread.none"));
      expect(root.textContent).not.toMatch(/先重抽|正在重抽/u);
      broken = false;
      elements(root).find((node) => node.tagName === "BUTTON" && node.textContent?.trim() === t("findings.halt.reread"))?.click();
      await settle();
      expect(root.textContent).not.toMatch(/没读到|重抽/u);
    } finally {
      await unmount(view);
      root.remove();
    }
  });

  test("grf_008 后台停着、暂停、只等用户的：不说正在做，照常给按钮", async () => {
    const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
    const segment = (name: string, state: string, pending: number, waiting: unknown[] = []) => ({ segment: name, state, total: 9, done: 0, running: 0, pending, failed: 0, waiting });
    const consent = [{ condition: "rules_changed", count: 10 }];
    const patch = { risk: "rules_changed", stale_findings: 44, rules_changed: rules } as const;
    const offered = (text: string, buttons: HTMLButtonElement[]): void => {
      expect(text).toContain("还差 10 份资料");
      expect(buttons.map((button) => button.textContent?.trim())).toEqual([t("findings.run.recalculate")]);
    };
    try {
      setStatus({ caught_up: false, segments: [segment("parse", "queued", 5), segment("extract", "waiting", 0, [{ condition: "sandbox_unavailable", count: 3 }]), segment("graph", "idle", 0), segment("risk", "waiting", 0, consent), segment("llm", "queued", 7)] });
      await show(patch, 44, offered);
      setStatus({ caught_up: false, segments: [segment("graph", "queued", 4), segment("risk", "queued", 2, consent)] });
      await show(patch, 44, (text, buttons) => {
        expect(text).toContain("还剩 6 份资料");
        expect(buttons).toHaveLength(0);
      });
      paused.on = true;
      await show(patch, 44, offered);
      // 自己在做的几步停了：写已暂停，给恢复；只剩风险的，直接在这一页接着算
      await show({ risk: "pending", pending_documents: 2, waiting_upstream: 4 }, 44, (text, buttons) => {
        expect(text).toContain("还剩 6 份资料");
        expect(text).toContain("后台处理已暂停");
        buttons[0]?.click();
        expect(setAllPaused).toHaveBeenCalledWith(false);
      });
    } finally {
      setStatus(null);
    }
  });

  test("grf_008 只剩跨资料的、后台试过没有进展：写真实原因，给继续", async () => {
    const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
    const status = (graph: number) => ({
      caught_up: false,
      segments: [
        { segment: "graph", state: graph > 0 ? "queued" : "idle", total: 9, done: 0, running: 0, pending: graph, failed: 0 },
        { segment: "risk", state: "queued", total: 9, done: 9, running: 0, pending: 0, failed: 0 },
      ],
    });
    const shared = { risk: "pending", shared_pending: true } as const;
    try {
      setStatus(status(0));
      await show(shared, 44, (text, buttons) => {
        expect(text).toContain("后台正在更新风险");
        expect(buttons).toHaveLength(0);
      });
      for (const [why, said] of [["idle", "没有进展"], ["lock", "别的程序正占着"], ["error", "磁盘满了"]] as const) {
        stall.why = { why, ...(why === "error" ? { message: "磁盘满了" } : {}) };
        startFindingRun.mockClear();
        setStatus(status(0));
        await show(shared, 44, (text, buttons) => {
          expect(text).toContain("跨资料的发现");
          expect(text).toContain(said);
          expect(text).not.toContain("正在更新");
          buttons[0]?.click();
          expect(startFindingRun).toHaveBeenCalledTimes(1);
        });
        nudgeRunner.mockClear();
        setStatus(status(3));
        await show(shared, 44, (text, buttons) => {
          expect(text).toContain("还剩 3 份资料");
          buttons[0]?.click();
          expect(nudgeRunner, "图谱也没做完：让后台马上再试").toHaveBeenCalledTimes(1);
        });
      }
    } finally {
      setStatus(null);
    }
  });

  test("grf_008 新结果没读到：自动再试一次，还不行就照实说，不露出旧的全部重算", async () => {
    const { setStatus } = (await import("./pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
    const risk = (state: string) => ({ caught_up: state === "idle", segments: [{ segment: "risk", state, total: 9, done: 0, running: 0, pending: state === "idle" ? 0 : 9, failed: 0 }] });
    const coverage: FindingCoverage = { ...base, risk: "rules_changed", stale_findings: 44, rules_changed: rules };
    let ok = true;
    call.mockImplementation((name: string) =>
      Promise.resolve(ok ? { ok, data: name === "finding.stats" ? stats(coverage, 44) : { items: [], coverage }, notices: [], suggestions: [] } : { ok, error: { code: "BUSY", message: "库忙" }, notices: [], suggestions: [] }),
    );
    vi.useFakeTimers();
    const root = document.createElement("div");
    document.body.appendChild(root);
    setStatus(risk("queued"));
    const view = mount(Findings, { target: root });
    const pass = async (ms: number): Promise<void> => {
      await vi.advanceTimersByTimeAsync(ms);
      await tick();
    };
    try {
      await pass(100);
      ok = false;
      setStatus(risk("idle"));
      await pass(1000);
      expect(root.textContent).toContain("后台正在更新风险");
      await pass(6000);
      expect(root.textContent).toContain("最新的结果没读到");
      expect(root.textContent).not.toContain("全部重算");
      ok = true;
      elements(root).find((node) => node.tagName === "BUTTON" && node.textContent?.trim() === t("findings.halt.reread"))?.click();
      await pass(100);
      expect(root.textContent).toContain("全部重算");
    } finally {
      await unmount(view);
      root.remove();
      setStatus(null);
      vi.useRealTimers();
    }
  });

  test("grf_008 还在做没有：别的程序正在做的暂停也拦不住，图谱收尾也算", () => {
    const status = (segment: object) => ({ caught_up: false, segments: [{ total: 9, done: 0, running: 0, pending: 0, failed: 0, ...segment }] }) as unknown as PipelineStatus;
    const none = (): boolean => false;
    expect(chainLeft(null, none, false)).toBeNull();
    expect(chainLeft(status({ segment: "graph", state: "queued", pending: 3, running: 1 }), none, false)).toBe(4);
    expect(chainLeft(status({ segment: "graph", state: "queued", pending: 3 }), () => true, true)).toBeNull();
    expect(chainLeft(status({ segment: "graph", state: "running", pending: 3 }), () => true, true)).toBe(3);
    expect(chainLeft(status({ segment: "graph", state: "queued", summary_pending: true }), none, false)).toBe(0);
    expect(chainLeft(status({ segment: "extract", state: "queued", summary_pending: true }), none, false), "导航摘要不影响风险").toBeNull();
    expect(chainLeft(status({ segment: "risk", state: "queued" }), none, false), "只剩跨资料的").toBe(0);
    expect(chainLeft(status({ segment: "risk", state: "queued", pending: 2 }), none, true), "暂停了任意一段，风险也停").toBeNull();
  });

  test("grf_008 风险在跑时，还没排进来的份数归零也算有变化", () => {
    const status = (count: number) =>
      ({ caught_up: false, segments: [{ segment: "risk", state: "queued", total: 15, done: 0, running: 0, pending: 8, failed: 0, waiting: count > 0 ? [{ condition: "rules_changed", count }] : [] }] }) as unknown as PipelineStatus;
    expect(riskProgress(status(7))).not.toBe(riskProgress(status(0)));
    expect(riskProgress(status(7)), "只看有没有，不跟着每一批变").toBe(riskProgress(status(3)));
  });
});

describe("归档项目", () => {
  test("grf_008 什么都不能做：只说不全，不给点不了的按钮", async () => {
    archived.on = true;
    for (const patch of [{ risk: "pending" }, { risk: "backfill_required", stale_findings: 3 }] as const) {
      await show(patch, 3, (text, buttons) => {
        expect(text).toContain(t("findings.coverage.archived"));
        expect(buttons).toHaveLength(0);
      });
      expect(overviewFindingsText(stats({ ...base, ...patch }, 3), { archived: true }).key).toBe("overview.findings.partial.archived");
    }
    await show({}, 3, (text) => expect(text, "都算完的不提").not.toContain("没做完"));
  });
});
