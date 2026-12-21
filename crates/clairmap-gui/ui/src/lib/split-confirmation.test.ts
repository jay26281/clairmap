// REQ: ERS-005
// 拒绝后的确认只适用于用户刚刚核对的请求。
import { parse } from "svelte/compiler";
import { ScriptTarget, transpileModule } from "typescript";
import { describe, expect, it, vi } from "vitest";

import { exportParams, type FindingFilters } from "./findings";
import { canConfirmCurrent, confirmationKey } from "./notices";
import type { QaAbout } from "./qa";

const splitError = {
  code: "ENTITY_ID_SPLIT",
  message: "编号涉及拆分",
  advice: {
    code: "entity.split_reassigned_id",
    message: "确认当前一方",
    params: { can_confirm_current: true, successor_entity_ids: ["ent_0123456789abcdef0123456789abcdef"] },
  },
};
const rejected = { ok: false, error: splitError, notices: [], suggestions: [] };
const sent = vi.hoisted(() => vi.fn());
vi.mock("./state.svelte", () => ({
  app: { currentId: "project" },
  available: () => true,
  availableAll: () => true,
  call: async () => ({ ok: true, notices: [], suggestions: [] }),
  callStreaming: (name: string, params: object) => sent(name, params),
  cancelCall: vi.fn(),
  navigate: vi.fn(),
  pushNotice: vi.fn(),
  setInspectorOpen: vi.fn(),
  withProject: (params: object) => ({ ...params, project: "project" }),
}));

const { ask, canRetryCurrent, invalidateCurrentRetry, qa, retryCurrent: confirm } = await import("./qa-state.svelte");
const fileSystemModule = "node:fs";
const { readFileSync } = (await import(/* @vite-ignore */ fileSystemModule)) as {
  readFileSync(path: URL, encoding: "utf8"): string;
};

describe("ERS-005 问答确认", () => {
  const about: QaAbout = { type: "entity", id: "X" };
  const owner = Symbol("composer");
  const original = { owner, question: "原题", config: "external", about };
  // 这个调用模拟编辑后仍收到的旧按钮点击，验证状态层也会重新核对输入。

  it.each([
    ["只改模型", { ...original, config: "local" }],
    ["只改题目", { ...original, question: "新题" }],
    ["只清实体", { owner, question: original.question, config: original.config }],
  ])("%s后不能确认旧问答", async (_name, edited) => {
    sent.mockReset().mockResolvedValue(rejected);
    qa.project = "project";
    qa.current = "conversation";
    await ask(original.question, original);
    expect(qa.currentRetry).not.toBeNull();
    expect(canRetryCurrent(edited)).toBe(false);
    expect(await confirm(edited)).toBe(false);
    expect(sent).toHaveBeenCalledTimes(1);

    await ask(edited.question, edited);
    expect(sent).toHaveBeenLastCalledWith("qa.ask", {
      project: "project", conversation_id: "conversation",
      question: edited.question, config: edited.config,
      ...("about" in edited ? { about: edited.about } : {}),
    });
  });

  it("题目、模型和实体一致时可以显式确认", async () => {
    sent.mockReset().mockResolvedValue(rejected);
    qa.project = "project";
    qa.current = "conversation";
    await ask(original.question, original);
    expect(canRetryCurrent(original)).toBe(true);
    expect(await confirm(original)).toBe(true);
    expect(sent).toHaveBeenLastCalledWith("qa.ask", {
      project: "project", conversation_id: "conversation", question: original.question,
      config: original.config, about, current: true,
    });
  });

  it("等待回包期间编辑过时，旧回包不恢复输入或确认", async () => {
    let finish!: (reply: typeof rejected) => void;
    sent.mockReset().mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    const request = ask(original.question, original);
    invalidateCurrentRetry(owner);
    finish(rejected);
    await request;
    expect(qa.restore).toBeNull();
    expect(qa.currentRetry).toBeNull();
  });
});

type Tag = {
  start: number;
  end: number;
  type: string;
  name?: string;
  attributes?: { name: string; value: { expression: Tag } }[];
  test?: Tag;
};

// 在 Node 中运行页面的实际导出回调，把 Tauri 文件选择和命令通道替换为测试桩。
function exportControls(call: (name: string, params: object) => Promise<unknown>) {
  const source = readFileSync(new URL("../pages/Findings.svelte", import.meta.url), "utf8");
  const tree = parse(source, { modern: true });
  function find(node: unknown, condition?: Tag): { handler: Tag; condition: Tag } | undefined {
    if (!node || typeof node !== "object") return;
    const tag = node as Tag;
    if (tag.type === "IfBlock") condition = tag.test;
    if (tag.type === "RegularElement" && tag.name === "button" &&
        source.slice(tag.start, tag.end).includes('t("entity.split.use_current")')) {
      const handler = tag.attributes?.find((entry) => entry.name === "onclick")?.value.expression;
      if (handler && condition) return { handler, condition };
    }
    for (const child of Object.values(node)) {
      for (const entry of Array.isArray(child) ? child : [child]) {
        const result = find(entry, condition);
        if (result) return result;
      }
    }
  }
  const button = find(tree.fragment);
  if (!button) throw new Error("找不到导出确认按钮");
  const from = source.indexOf("// —— 导出（finding export）");
  const to = source.indexOf("function filterChip", from);
  const fragment = (range: Tag) => source.slice(range.start, range.end);
  const body = transpileModule(`
    const app = { currentId: "project" };
    const filters = { entity: "X" };
    const identity = <T>(value: T) => value;
    const $state = identity, $derived = identity, $effect = (_: unknown) => {};
    const untrack = <T>(read: () => T) => read();
    const available = () => true, hasArg = () => true;
    const withProject = (params: object) => ({ ...params, project: app.currentId });
    const pickPaths = async () => ["example.csv"];
    const pushNotice = () => {}, t = (value: string) => value;
    ${source.slice(from, to)}
    return {
      filters, exportForm, toggleExport, runExport,
      canConfirm: () => !!(${fragment(button.condition)}),
      confirm: (${fragment(button.handler)})
    };
  `, { compilerOptions: { target: ScriptTarget.ES2022 } }).outputText;
  return new Function("call", "exportParams", "canConfirmCurrent", "confirmationKey", body)(call, exportParams, canConfirmCurrent, confirmationKey) as {
    filters: FindingFilters;
    exportForm: { format: string; rows: string; withValues: boolean };
    toggleExport: () => void;
    runExport: () => Promise<void>;
    canConfirm: () => boolean;
    confirm: () => Promise<void> | void;
  };
}

describe("ERS-005 发现导出确认", () => {
  it.each([
    ["取消包含原值", (form: ReturnType<typeof exportControls>) => { form.exportForm.withValues = false; }, { without_values: true }],
    ["换筛选", (form: ReturnType<typeof exportControls>) => { form.filters.entity = "Y"; }, { entity: "Y" }],
  ])("%s后拒绝旧确认，重新导出使用当前参数", async (_name, edit, expected) => {
    const write = vi.fn().mockResolvedValue(rejected);
    const form = exportControls(write);
    form.toggleExport();
    await form.runExport();
    expect(form.canConfirm()).toBe(true);
    edit(form);
    await form.confirm();
    expect(write).toHaveBeenCalledTimes(1);
    expect(form.canConfirm()).toBe(false);
    await form.runExport();
    expect(write).toHaveBeenLastCalledWith("finding.export", expect.objectContaining(expected));
    expect(write.mock.lastCall?.[1]).not.toHaveProperty("current");
  });

  it("表单一致时按当前选项显式确认", async () => {
    const write = vi.fn().mockResolvedValue(rejected);
    const form = exportControls(write);
    form.exportForm.withValues = false;
    form.toggleExport();
    await form.runExport();
    expect(form.canConfirm()).toBe(true);
    await form.confirm();
    expect(write).toHaveBeenLastCalledWith("finding.export", {
      project: "project", entity: "X", out: "example.csv", without_values: true, current: true,
    });
  });
});
