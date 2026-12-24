// 发现页一次只给一步：该先重抽时不叫人先算风险；哪里都不写“0 份”。
// REQ: GRF-008、PLT-019
import { mount, tick, unmount } from "svelte";
import { beforeEach, describe, expect, test, vi } from "vitest";
import Findings from "../pages/Findings.svelte";
import { type FindingCoverage, findingStep, type FindingStats } from "./findings";
import { t } from "./i18n";
import { overviewFindingsText } from "./overview-findings";

const { call, startExtract, startFindingRun } = vi.hoisted(() => ({ call: vi.fn(), startExtract: vi.fn(), startFindingRun: vi.fn() }));
vi.mock("./state.svelte", () => ({
  app: { currentId: "project", job: null, findingRun: null, route: { page: "findings", filters: {} } },
  available: () => true,
  availableAll: () => true,
  call,
  callBackground: call,
  currentRules: () => ({ names: [], content: [] }),
  entityType: () => ({ name: "" }),
  findingRunning: () => false,
  goBack: vi.fn(),
  goForward: vi.fn(),
  hasArg: () => true,
  hasProjectOutput: () => true,
  navigate: vi.fn(),
  openOverlay: vi.fn(),
  projectArchived: () => false,
  pushNotice: vi.fn(),
  replaceRoute: vi.fn(),
  setInspectorOpen: vi.fn(),
  startExtract,
  startFindingRun,
  withProject: (params: object) => params,
}));
vi.mock("./pipeline-state.svelte", () => ({ anyPaused: () => false, currentStatus: () => null, refreshPipeline: vi.fn() }));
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
  startExtract.mockResolvedValue(null);
});

describe("该先重抽", () => {
  test("grf_008 有旧版算的发现：只给重抽一个按钮，不说没做过风险分析", async () => {
    const patch = { risk: "backfill_required", stale_findings: 44, waiting_upstream: 15, rules_changed: rules, failed: 1, reextract_first: 15 } as const;
    await show(patch, 44, (text, buttons) => {
      expect(text).toContain("先重抽 15 份资料");
      expect(text).toContain("旧版算的");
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
