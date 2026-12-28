// 概览“风险发现”一块按覆盖状态写（试用反馈 22 号）：从没分析、正在分析、没覆盖完、已追平且为 0 这几种，文字各不相同；
// 只有已追平且为 0 时才写“没有发现”；没追平时有已算出的发现照常列数目，并注明还没分析完。
// REQ: GRF-008
import { describe, expect, it } from "vitest";

import type { FindingCoverage, FindingStats } from "./findings";
import { t } from "./i18n";
import { overviewFindingsText } from "./overview-findings";
import { unpublishedText } from "./pipeline";

async function readText(relative: string): Promise<string> {
  const name = "node:fs";
  const fs = (await import(/* @vite-ignore */ name)) as { readFileSync(path: URL, encoding: "utf8"): string };
  return fs.readFileSync(new URL(relative, import.meta.url), "utf8");
}

function stats(coverage: Partial<FindingCoverage>, high = 0): FindingStats {
  return {
    by_type: [],
    by_severity: high > 0 ? [{ code: "high", count: high }] : [],
    by_band: [],
    by_state: [],
    excluded: [],
    coverage: { projection: "current", risk: "current", pending_documents: 0, stale_findings: 0, ...coverage },
  };
}

function text(value: FindingStats | null): string {
  const view = overviewFindingsText(value);
  return view.key ? t(view.key, view.vars) : "";
}

const NONE = t("overview.findings.none");

describe("概览的风险发现按覆盖状态写", () => {
  const never = stats({ risk: "backfill_required" });
  const running = stats({ risk: "pending", pending_documents: 3 });
  const rules = stats({ risk: "rules_changed", stale_findings: 2 });
  const graph = stats({ projection: "pending" });
  const done = stats({});

  it("grf_008_四种状态的文字各不相同，只有已追平且为 0 才写“没有发现”", () => {
    const texts = [never, running, rules, graph, done].map(text);
    expect(new Set(texts).size).toBe(texts.length);
    expect(text(done)).toBe(NONE);
    for (const value of [never, running, rules, graph]) {
      expect(text(value)).not.toBe(NONE);
      expect(text(value)).not.toContain("没有发现");
    }
    expect(text(never)).toContain("还没做过风险分析");
    expect(text(running)).toContain("正在分析");
    expect(text(running)).toContain("3");
    expect(text(null)).toBe(t("overview.findings.loading"));
  });

  it("grf_008_规则变了又只剩失败的，先说规则，不写“还有 0 份”", () => {
    const failed = { risk: "pending" as const, failed: 2, rules_changed: { recalculating: false, documents: 3 } };
    expect(overviewFindingsText(stats(failed)).key).toBe("overview.findings.rules");
    expect(overviewFindingsText(stats(failed, 4)).key).toBe("overview.findings.partial.rules");
    expect(overviewFindingsText(stats({ risk: "pending", pending_documents: 3, rules_changed: { recalculating: true, documents: 0 } })).key).toBe("overview.findings.pending");
  });

  it("grf_008_规则变了又有资料图谱放不下，两个原因都写", () => {
    const both = {
      risk: "rules_changed" as const,
      rules_changed: { recalculating: false, documents: 3 },
      unpublished: { total: 1, tables: 1, waiting_risk: 0, documents: [] },
    };
    for (const count of [0, 4]) {
      expect(text(stats(both, count))).toContain("风险规则已更新");
      expect(text(stats(both, count))).toContain("图谱放不下");
      // 正在重新处理的、别的失败不说成放不下
      const other = { ...both, unpublished: { ...both.unpublished, tables: 0 } };
      expect(text(stats(other, count))).toContain("另有资料没能更新到图谱");
      expect(text(stats(other, count))).not.toContain("放不下");
    }
  });

  it("grf_008_没追平时有已算出的发现照常列数目，并注明还没分析完", () => {
    for (const coverage of [{ risk: "pending" as const, pending_documents: 2 }, { risk: "backfill_required" as const }, { projection: "pending" as const }]) {
      const view = overviewFindingsText(stats(coverage, 4));
      expect(view.counts).toBe(true);
      expect(text(stats(coverage, 4))).toContain("还没分析完");
    }
    const done = overviewFindingsText(stats({}, 4));
    expect(done).toEqual({ counts: true, key: null, vars: {} });
  });

  it("grf_008_活都做完但有资料没算风险或图片没识别时，不写“没有发现”", () => {
    const unpublished = { total: 1, tables: 0, not_analyzed: 1, waiting_risk: 0, documents: [] };
    const ocr_skipped = { total: 1, documents: [], command: "" };
    for (const coverage of [{ unpublished }, { ocr_skipped }]) {
      expect(text(stats(coverage))).toBe(t("overview.findings.unread"));
      expect(text(stats(coverage))).toBe("读到的资料里没有发现；有资料没读成、没读全或还不支持，结果不全。");
      expect(overviewFindingsText(stats(coverage, 4))).toEqual({ counts: true, key: "overview.findings.partial.unread", vars: {} });
    }
  });

  // REQ: ING-001（D201：与流水线面板同一个说法）
  it("ing_001_有资料没进图谱时，概览与流水线面板说的是同一回事", () => {
    const base = { total: 1, tables: 0, waiting_risk: 0, documents: [] };
    for (const [hint, word] of [
      [{ ...base, tables: 1 }, "放不下"],
      [{ ...base, reprocessing: 1 }, "正在重新处理"],
      [{ ...base }, "没能更新到图谱"],
      [{ ...base, total: 2, tables: 1, reprocessing: 1 }, "放不下"],
    ] as const) {
      expect(unpublishedText(hint)).toContain(word);
      for (const high of [0, 4]) {
        const shown = text(stats({ risk: "pending", unpublished: hint }, high));
        expect(shown).toContain(word);
        expect(shown).not.toContain("没有发现");
      }
    }
    expect(text(stats({ risk: "pending", unpublished: { ...base, reprocessing: 1 } }))).not.toContain("放不下");
  });

  it("grf_008_文案不出现需求编号与英文状态码", () => {
    const all = [stats({ risk: "backfill_required" }), stats({ risk: "pending", pending_documents: 1 }), stats({ risk: "rules_changed" }), stats({ projection: "failed" })]
      .flatMap((value) => [value, { ...value, by_severity: [{ code: "low" as const, count: 1 }] }])
      .map(text);
    for (const line of all) {
      expect(line).not.toMatch(/[A-Z]{2,}-\d{3}|backfill|pending|rules_changed|[A-Za-z]+Required/);
    }
  });

  it("grf_008_概览页按覆盖状态取文字，不再只看条数是不是 0", async () => {
    const page = await readText("../pages/Overview.svelte");
    expect(page).toContain("overviewFindingsText(");
    expect(page).not.toMatch(/findingTotal === 0/);
  });
});
