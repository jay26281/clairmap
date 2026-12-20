// 项目的称呼与回执归属（试用反馈 #112、#129）：称呼是“简称 · 项目名”，相同只写一次，没简称用公司名，
// 同名的两个项目再加公司全称；任何情况都不显示项目 ID（gui.md 5.3）。导入、解析、抽取、语义分析的回执
// 记开始时的项目：长操作途中切了项目，回执仍记在原项目名下，导入完成的“查看这一批”只在仍是那个项目时带按钮。
// REQ: PRJ-004
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProjectSummary } from "./commands";

const summary = (fields: Partial<ProjectSummary> & { id: string }): ProjectSummary => ({
  status: "active",
  is_default: false,
  current: false,
  ...fields,
});

/** 挂起的长操作：测试放行时才回来。 */
let release: () => void = () => {};
const HELD = new Set(["import", "parse.run", "extract.run", "llm.run"]);
const REPLY: Record<string, unknown> = {
  import: { counts: { imported: 3, duplicate: 0, failed: 0 }, batch: { batch_id: "b1" } },
  "parse.run": { done: 2, failed: 0 },
  "extract.run": { done: 2, failed: 0, mentions_new: 5 },
  "llm.run": { results: [], remaining: 0, paused: false, skipped: [] },
};

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: () => Promise.resolve(true),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string) => {
    const reply = { ok: true, data: REPLY[name] ?? null, notices: [], suggestions: [] };
    if (HELD.has(name)) {
      return new Promise((resolve) => {
        release = () => resolve(reply);
      });
    }
    return Promise.resolve(reply);
  },
}));

const state = await import("./state.svelte");

const A = summary({ id: "p-aaaa-0001", short_name: "甲", company_name: "甲科技有限公司", project_name: "渗透测试" });
const B = summary({ id: "p-bbbb-0002", short_name: "乙", company_name: "乙集团有限公司", project_name: "乙" });

describe("项目的称呼（#112、#129）", () => {
  const cases: [string, ProjectSummary, ProjectSummary[], string][] = [
    ["简称与项目名不同", A, [A, B], "甲 · 渗透测试"],
    ["简称与项目名相同只写一次", B, [A, B], "乙"],
    ["缺简称时用公司名", summary({ id: "p-cccc-0003", company_name: "丙有限公司", project_name: "审计" }), [], "丙有限公司 · 审计"],
    ["默认项目", summary({ id: "p-dddd-0004", is_default: true }), [], "默认项目"],
    ["什么名字都没有", summary({ id: "p-eeee-0005" }), [], "未命名项目"],
  ];
  for (const [title, project, all, expected] of cases) {
    it(`prj_004 ${title}`, () => {
      const text = state.projectLabel(project, all);
      expect(text).toBe(expected);
      expect(text).not.toContain(project.id);
    });
  }

  it("prj_004 两个项目同名时加公司全称；连公司全称也相同就不再加，也不显示 ID", () => {
    const one = summary({ id: "p-ffff-0006", short_name: "丁", company_name: "丁一有限公司", project_name: "审计" });
    const two = summary({ id: "p-gggg-0007", short_name: "丁", company_name: "丁二有限公司", project_name: "审计" });
    expect(state.projectLabel(one, [one, two])).toBe("丁 · 审计（丁一有限公司）");
    expect(state.projectLabel(two, [one, two])).toBe("丁 · 审计（丁二有限公司）");
    const twin = { ...two, company_name: "丁一有限公司" };
    const text = state.projectLabel(one, [one, twin]);
    expect(text).toBe("丁 · 审计");
    expect(text).not.toContain(one.id);
    expect(state.projectTitle(summary({ id: "p-hhhh-0008" }))).not.toContain("p-hhhh-0008");
  });
});

describe("回执记开始时的项目（#112、#129）", () => {
  beforeEach(() => {
    state.app.projects = [A, B];
    state.app.currentId = A.id;
    state.app.job = null;
    state.app.activity = [];
    state.app.notices = [];
  });

  it("prj_004 导入挂起时切到乙再放行：回执记在甲名下，“查看这一批”不带按钮", async () => {
    state.app.staged = ["C:/资料/a.txt"];
    const running = state.startImport({ recursive: false, source: "" });
    await state.switchProject(B.id);
    release();
    await running;
    expect(state.app.activity[0]?.projectId).toBe(A.id);
    const notice = state.app.notices.find((entry) => entry.text.includes("3"));
    expect(notice).toBeDefined();
    expect(notice?.action).toBeUndefined();
  });

  it("prj_004 导入途中没切项目：“查看这一批”带按钮", async () => {
    state.app.staged = ["C:/资料/a.txt"];
    const running = state.startImport({ recursive: false, source: "" });
    release();
    await running;
    expect(state.app.activity[0]?.projectId).toBe(A.id);
    expect(state.app.notices.find((entry) => entry.text.includes("3"))?.action).toBeDefined();
  });

  const others: [string, () => Promise<unknown>][] = [
    ["解析", () => state.startParse()],
    ["抽取", () => state.startExtract()],
    ["语义分析", () => state.startAnalysis()],
  ];
  for (const [title, start] of others) {
    it(`prj_004 ${title}挂起时切到乙再放行：回执记在甲名下`, async () => {
      const running = start();
      await state.switchProject(B.id);
      release();
      await running;
      expect(state.app.activity[0]?.projectId).toBe(A.id);
    });
  }
});
