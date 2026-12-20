// 属于项目的 sticky 建议切项目后不作用到新项目（待办池 55a）：核心提示记下请求发出时的项目；
// 切到别的项目后，项目级动作（整理图谱、补建、重试失败、去看失败）的按钮去掉，文字前标“上一个项目（称呼）：”，
// 提示本身留到用户关掉。切换前发出、切换后才回来的同类提示也这样。全局的（主密钥这类没有动作的、模型配置）不动。
// REQ: PLT-004
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProjectSummary } from "./commands";

const project = (id: string, short: string, name: string): ProjectSummary => ({
  id,
  short_name: short,
  company_name: `${short}有限公司`,
  project_name: name,
  status: "active",
  is_default: false,
  current: false,
});
const A = project("p-a", "甲", "渗透测试");
const B = project("p-b", "乙", "乙");

const FAILED = "有 2 份资料的图谱整理失败。";
const MASTER_KEY = "主密钥在 X，请备份。";
const SET_TIER = "还没有选模型档位。";

const COMMANDS = ["doc.show", "config.get", "llm.config-list", "extract.run", "pipeline.status", "pipeline.failures", "pipeline.retry", "project.use", "project.list"];
const manifest = COMMANDS.map((name) => ({ name, effect: "read_only", scope: "project", password_input: false }));

/** 为真时下一条 doc.show 挂起，测试放行时才回来。 */
let held = false;
let release: () => void = () => {};

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: () => Promise.resolve(true),
  commandManifest: () => Promise.resolve(manifest),
  displayRules: () => Promise.resolve({ names: [[0, 31]], content: [[0, 8]] }),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string) => {
    const reply = {
      ok: true,
      data: name === "project.list" ? { projects: [A, B], current_id: state.app.currentId ?? A.id } : null,
      // doc.show 带回项目级的 sticky 建议；config.get 带回没有动作的一次性提示；llm.config-list 带回去模型设置的建议
      notices: name === "config.get" ? [MASTER_KEY] : [],
      advice:
        name === "doc.show"
          ? [{ code: "graph.projection_failed", message: FAILED }]
          : name === "llm.config-list"
            ? [{ code: "llm.set_tier", message: SET_TIER }]
            : [],
      suggestions: [],
    };
    if (name === "doc.show" && held) {
      held = false;
      return new Promise((resolve) => {
        release = () => resolve(reply);
      });
    }
    return Promise.resolve(reply);
  },
}));

const state = await import("./state.svelte");

const find = (needle: string) => state.app.notices.filter((notice) => notice.text.includes(needle));

describe("属于项目的 sticky 建议（55a）", () => {
  beforeEach(async () => {
    state.app.currentId = null;
    await state.start();
    state.app.currentId = A.id;
    state.app.notices = [];
    held = false;
  });

  it("plt_004 甲带回的“去看失败”切到乙后还在，没有按钮，文字标上一个项目", async () => {
    await state.call("doc.show", { document: "d1" });
    expect(find(FAILED)).toHaveLength(1);
    expect(find(FAILED)[0]?.action).toBeDefined();
    await state.switchProject(B.id);
    const [notice] = find(FAILED);
    expect(find(FAILED)).toHaveLength(1);
    expect(notice?.action).toBeUndefined();
    expect(notice?.text).toBe(`上一个项目（甲 · 渗透测试）：${FAILED}`);
    // 切回甲也不恢复按钮，只标一次
    await state.switchProject(A.id);
    expect(find(FAILED)[0]?.action).toBeUndefined();
    expect(find(FAILED)[0]?.text).toBe(`上一个项目（甲 · 渗透测试）：${FAILED}`);
  });

  it("plt_004 切换前发出、切换后才回来的同类提示也去掉按钮、标上一个项目", async () => {
    held = true;
    const late = state.call("doc.show", { document: "d1" });
    await state.switchProject(B.id);
    release();
    await late;
    const [notice] = find(FAILED);
    expect(find(FAILED)).toHaveLength(1);
    expect(notice?.action).toBeUndefined();
    expect(notice?.text.startsWith("上一个项目（甲 · 渗透测试）：")).toBe(true);
  });

  it("plt_004 乙里带回的同类提示不顶掉甲那条，自己照常带按钮", async () => {
    await state.call("doc.show", { document: "d1" });
    await state.switchProject(B.id);
    await state.call("doc.show", { document: "d2" });
    const notices = find(FAILED);
    expect(notices).toHaveLength(2);
    expect(notices.filter((notice) => notice.action !== undefined)).toHaveLength(1);
    expect(notices.find((notice) => notice.action !== undefined)?.text).toBe(FAILED);
  });

  it("plt_004 主密钥这类没有动作的 sticky 提示与模型配置的提示切项目后不受影响", async () => {
    await state.call("config.get", { key: "x" });
    await state.call("llm.config-list", {});
    expect(find(SET_TIER)[0]?.action).toBeDefined();
    await state.switchProject(B.id);
    expect(find(MASTER_KEY).map((notice) => notice.text)).toEqual([MASTER_KEY]);
    expect(find(SET_TIER).map((notice) => notice.text)).toEqual([SET_TIER]);
    expect(find(SET_TIER)[0]?.action).toBeDefined();
  });
});
