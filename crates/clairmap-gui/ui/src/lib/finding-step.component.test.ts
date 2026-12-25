// 发现页一次只给一步：该先重抽时不叫人先算风险；哪里都不写“0 份”。
// REQ: GRF-008、PLT-019
import { mount, tick, unmount } from "svelte";
import { beforeEach, describe, expect, test, vi } from "vitest";
import Findings from "../pages/Findings.svelte";
import { type FindingCoverage, findingStep, type FindingStats } from "./findings";
import { t } from "./i18n";
import { overviewFindingsText } from "./overview-findings";

const { app, call, navigate, openFailures, startExtract, startFindingRun } = vi.hoisted(() => ({
  navigate: vi.fn(),
  openFailures: vi.fn(),
  app: { currentId: "project", job: null as unknown, findingRun: null as unknown, route: { page: "findings", filters: {} } },
  call: vi.fn(),
  startExtract: vi.fn(),
  startFindingRun: vi.fn(),
}));
vi.mock("./state.svelte", () => ({
  app,
  available: () => true,
  availableAll: () => true,
  call,
  callUrgent: call,
  readRound: () => ({ call, drop: vi.fn() }),
  callBackground: call,
  currentRules: () => ({ names: [], content: [] }),
  entityType: () => ({ name: "" }),
  findingRunning: () => false,
  goBack: vi.fn(),
  goForward: vi.fn(),
  hasArg: () => true,
  hasProjectOutput: () => true,
  navigate,
  openFailures,
  openOverlay: vi.fn(),
  projectArchived: () => false,
  pushNotice: vi.fn(),
  replaceRoute: vi.fn(),
  setInspectorOpen: vi.fn(),
  startExtract,
  startFindingRun,
  withProject: (params: object) => params,
}));
vi.mock("./pipeline-state.svelte", async () => {
  const { fromStore, writable } = await import("svelte/store");
  const status = fromStore(writable<unknown>(null));
  return { anyPaused: () => false, currentStatus: () => status.current, pipeline: { riskRuns: 0 }, refreshPipeline: vi.fn(), setStatus: (next: unknown) => (status.current = next) };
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
    expect(overviewFindingsText(stats({ ...base }, 44), true).key).toBe("overview.findings.partial.reextracting");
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
});
