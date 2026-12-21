// 打开切换器、进入管理页时重读项目清单（试用反馈 #113）：命令行新建的项目要看得见；
// 命令行 `project use` 换了核心的当前项目，窗口不跟着换（验收 12-20）；只有窗口的项目已经被删时才换项目、回概览。
// REQ: PRJ-004
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProjectSummary } from "./commands";

const project = (id: string, short: string): ProjectSummary => ({
  id,
  short_name: short,
  company_name: `${short}有限公司`,
  status: "active",
  is_default: false,
  current: false,
});

let reply: { ok: boolean; data?: unknown; error?: { code: string; message: string } } = { ok: true, data: null };

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: () => Promise.resolve(true),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string) =>
    Promise.resolve(name === "project.list" ? { ...reply, notices: [], suggestions: [] } : { ok: true, data: null, notices: [], suggestions: [] }),
}));

const state = await import("./state.svelte");

const A = project("p-a", "甲");
const B = project("p-b", "乙");
const C = project("p-c", "丙");

describe("重读项目清单（#113）", () => {
  beforeEach(() => {
    state.app.projects = [A, B];
    state.app.currentId = A.id;
    state.app.route = { page: "docs", filters: {}, doc: "d1" };
  });

  it("prj_004 只更新清单：核心的当前项目换了也不改窗口的当前项目", async () => {
    reply = { ok: true, data: { projects: [A, B, C], current_id: C.id } };
    const outcome = await state.loadProjectList();
    expect(outcome.ok).toBe(true);
    expect(state.app.projects.map((entry) => entry.id)).toEqual([A.id, B.id, C.id]);
    expect(state.app.currentId).toBe(A.id);
    expect(state.app.route).toEqual({ page: "docs", filters: {}, doc: "d1" });
  });

  it("prj_004 读取失败：清单不变，返回错误", async () => {
    reply = { ok: false, error: { code: "INTERNAL", message: "读不到项目清单。" } };
    const outcome = await state.loadProjectList();
    expect(outcome.ok).toBe(false);
    expect(outcome.error?.message).toBe("读不到项目清单。");
    expect(state.app.projects).toEqual([A, B]);
    expect(state.app.currentId).toBe(A.id);
  });

  it("prj_004 refreshProjects：命令行换了当前项目、窗口的项目还在清单里，窗口不换、路由不变", async () => {
    reply = { ok: true, data: { projects: [A, B, C], current_id: B.id } };
    await state.refreshProjects();
    expect(state.app.currentId).toBe(A.id);
    expect(state.app.route).toEqual({ page: "docs", filters: {}, doc: "d1" });
  });

  it("prj_004 refreshProjects：窗口的项目不在清单里（被删），换到核心的当前项目并回概览", async () => {
    reply = { ok: true, data: { projects: [B, C], current_id: C.id } };
    await state.refreshProjects();
    expect(state.app.currentId).toBe(C.id);
    expect(state.app.route).toEqual({ page: "overview" });
  });

  it("prj_004 refreshProjects 读取失败：窗口的项目与路由都不动", async () => {
    reply = { ok: false, error: { code: "INTERNAL", message: "读不到项目清单。" } };
    await state.refreshProjects();
    expect(state.app.currentId).toBe(A.id);
    expect(state.app.projects).toEqual([A, B]);
    expect(state.app.route).toEqual({ page: "docs", filters: {}, doc: "d1" });
  });
});
