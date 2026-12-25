import { mount, tick, unmount } from "svelte";
import { fromStore, writable } from "svelte/store";
import { beforeEach, describe, expect, test, vi } from "vitest";
import QaPage from "../pages/Qa.svelte";
import QaPanel from "./components/QaPanel.svelte";
import Findings from "../pages/Findings.svelte";
import QaChat from "./components/QaChat.svelte";
import type { LlmConfigView } from "./commands";
import { t, type MessageKey } from "./i18n";
import type { QaAbout, QaConversation, QaTurn } from "./qa";
import { withStreamNotices, type Route } from "./state.svelte";

const { call, callBackground, callStreaming, pickPaths, streamNotices } = vi.hoisted(() => ({
  call: vi.fn(), callBackground: vi.fn(), callStreaming: vi.fn(), pickPaths: vi.fn(), streamNotices: vi.fn(),
}));

vi.mock("./state.svelte", async () => {
  const { fromStore, writable } = await import("svelte/store");
  const route = fromStore(writable<Route>({ page: "findings", filters: {} }));
  function setRoute(next: Route) { route.current = next; }
  return {
    app: { currentId: "project", job: null, get route() { return route.current; } },
    available: (name: string) => ["llm.config-list", "finding.export"].includes(name),
    availableAll: () => true,
    call,
    callBackground,
    callUrgent: call,
    readRound: () => ({ call, drop: vi.fn() }),
    hasProjectOutput: () => true,
    withStreamNotices: streamNotices,
    cancelCall: vi.fn(),
    currentRules: () => ({ names: [], content: [] }),
    entityType: vi.fn(),
    findingRunning: () => false,
    goBack: vi.fn(),
    goForward: vi.fn(),
    hasArg: () => false,
    navigate: setRoute,
    openOverlay: vi.fn(),
    projectArchived: () => false,
    pushNotice: vi.fn(),
    replaceRoute: setRoute,
    setInspectorOpen: vi.fn(),
    startFindingRun: vi.fn(),
    withProject: (params: object) => ({ ...params, project: "project" }),
  };
});
vi.mock("./pipeline-state.svelte", () => ({ pipeline: { riskRuns: 0, running: false }, currentStall: () => null, freshPipeline: () => Promise.resolve(), isPaused: () => false, anyPaused: () => false, currentStatus: () => null }));
vi.mock("./ipc", () => ({ pickPaths }));
vi.mock("@tauri-apps/api/core", () => ({
  Channel: class { onmessage?: (event: unknown) => void },
  invoke: (entry: string, { name, params, stream, token }: {
    name: string; params: object; stream: { onmessage: (event: unknown) => void }; token: string;
  }) => {
    expect(entry).toBe("run_command");
    return callStreaming(name, params, stream.onmessage, token);
  },
}));

const rejected = {
  ok: false, notices: [], suggestions: [],
  error: {
    code: "ENTITY_ID_SPLIT", message: "编号涉及拆分",
    advice: {
      code: "entity.split_reassigned_id", message: "请确认当前一方",
      params: {
        can_confirm_current: true, successor_entity_ids: ["ent_0123456789abcdef0123456789abcdef"],
        current_confirmation: "A".repeat(75),
        current_confirmation_deadline_ms: 300_000,
      },
    },
  },
};
const conversation: QaConversation = {
  project_id: "project", conversation_id: "conversation", title: "项目问答", turn_count: 0,
  created_hlc: { wall_ms: 0, counter: 0 }, updated_hlc: { wall_ms: 0, counter: 0 },
};
const entity: QaAbout = { type: "entity", id: "ent_abcdef0123456789abcdef0123456789" };
const credential = rejected.error.advice.params.current_confirmation;
const currentEntityId = "ent_11111111111111111111111111111111";
const successorEntityId = rejected.error.advice.params.successor_entity_ids[0]!;
const splitWithNumbers = { ...rejected, error: {
  ...rejected.error,
  message: `编号 ${entity.id} 涉及拆分。当前投影指向 ${currentEntityId}。另核实了 ${successorEntityId}。确认指的是当前这一方时，请在本窗口或本次交互命令中确认重试。`,
  advice: { ...rejected.error.advice, params: { ...rejected.error.advice.params,
    requested_entity_id: entity.id, current_entity_id: currentEntityId,
  } },
} };
const originalTurn: QaTurn = {
  project_id: "project", conversation_id: "conversation", turn_id: "original",
  question: "原题", about: entity, status: "cancelled", egress_attempted: false, elapsed_ms: 1,
  model: { config_id: "external-id", config_name: "external", protocol: "openai", model: "model",
    destination: "self-hosted", structured: "strict_parse", template_version: "qa-7" },
  counts: { model_attempts: 0, tool_attempts: 0, read_bytes: 0, admitted_bytes: 0, truncated: false, citation_count: 0 },
  citations: [], queries: [],
};

let activeDefault: "external" | "local";
let shownTurns: QaTurn[];
const ok = (data?: unknown) => ({ ok: true, notices: [], suggestions: [], data });

beforeEach(async () => {
  const { replaceRoute } = await import("./state.svelte");
  replaceRoute({ page: "findings", filters: { entity: entity.id } });
  activeDefault = "local";
  shownTurns = [];
  const { newConversation } = await import("./qa-state.svelte");
  await newConversation();
  pickPaths.mockReset().mockResolvedValue(["example.csv"]);
  streamNotices.mockReset().mockImplementation((request: Promise<unknown>) => request);
  callStreaming.mockReset().mockImplementation(async (_name: string, args) =>
    args.about?.type === "entity" || args.retry_of === originalTurn.turn_id ? rejected : ok());
  call.mockReset().mockImplementation(async (name: string, args) => {
    switch (name) {
      case "llm.config-list": return ok({ default: activeDefault, configs: [
        { name: "external", config_id: "external-id", kind: "self-hosted", is_default: activeDefault === "external", base_url: "https://fixture.invalid" },
        { name: "local", config_id: "local-id", kind: "local", is_default: activeDefault === "local", base_url: "http://localhost:54321" },
      ] });
      case "qa.create": return ok(conversation);
      case "qa.show": return ok({ conversation, turns: shownTurns });
      case "qa.list": return ok({ conversations: [conversation] });
      case "finding.list": return ok();
      case "finding.export": return args.entity === entity.id ? rejected : ok({ items: 0, with_values: false });
      default: throw new Error(`测试未设置命令 ${name}`);
    }
  });
  callBackground.mockReset().mockImplementation((...args) => call.getMockImplementation()!(...args));
});

function descendants(root: Node): HTMLElement[] {
  return Array.from(root.childNodes).flatMap((child) => [
    ...(child instanceof Element ? [child as HTMLElement] : []), ...descendants(child),
  ]);
}

function button(root: Node, key: MessageKey): HTMLElement | undefined {
  return descendants(root).find((element) => element.tagName === "BUTTON" && element.textContent?.trim() === t(key));
}

function click(root: Node, key: MessageKey): void {
  const control = button(root, key);
  if (!control) throw new Error(`没有按钮：${t(key)}`);
  control.click();
}

function conversationButton(root: Node, title: string): HTMLElement | undefined {
  return descendants(root).find((element) => element.getAttribute("class") === "qa-conv-open"
    && element.textContent?.includes(title));
}

async function clickReady(root: Node, key: MessageKey): Promise<void> {
  await tick();
  await vi.waitFor(() => expect(button(root, key)).toHaveProperty("disabled", false));
  click(root, key);
}

function labeled<T extends HTMLElement>(root: Node, key: MessageKey): T {
  const control = descendants(root).find((element) => element.getAttribute("aria-label") === t(key));
  if (!control) throw new Error(`没有控件：${t(key)}`);
  return control as T;
}

function editValue(control: HTMLSelectElement | HTMLTextAreaElement, value: string, event: "input" | "change"): void {
  control.value = value;
  control.dispatchEvent(new Event(event, { bubbles: true }));
}

function enter(draft: HTMLTextAreaElement): void {
  draft.dispatchEvent(Object.assign(new Event("keydown", { bubbles: true, cancelable: true }), { key: "Enter" }));
}

const confirmKey = "entity.split.use_current";

function mountChat(anchor: QaAbout | null = entity) {
  const root = document.body.appendChild(document.createElement("div"));
  const about = fromStore(writable<{ value: QaAbout; text: string } | null>(anchor ? { value: anchor, text: "测试实体" } : null));
  const chat = mount(QaChat, { target: root, props: {
    get about() { return about.current; }, onClearAbout: () => { about.current = null; },
  } });
  return { root, chat };
}

async function sendOriginalQuestion(root: Node, config: string | undefined = "external") {
  await vi.waitFor(() => expect(descendants(root).some((element) => element.tagName === "SELECT")).toBe(true));
  const model = labeled<HTMLSelectElement>(root, "qa.model");
  const draft = labeled<HTMLTextAreaElement>(root, "qa.input");
  if (config) editValue(model, `${config}-id`, "change");
  editValue(draft, "原题", "input");
  await clickReady(root, "qa.send");
  await vi.waitFor(() => expect(callStreaming).toHaveBeenCalledTimes(1));
  expect(qaArgs()).toMatchObject({
    project: "project", conversation_id: "conversation", question: "原题", ...(config ? { config } : {}), about: entity,
  });
  return { model, draft };
}

function qaArgs() {
  expect(callStreaming.mock.lastCall?.[0]).toBe("qa.ask");
  return callStreaming.mock.lastCall?.[1] as Record<string, unknown> | undefined;
}

function modelBadge(control: HTMLElement): HTMLElement | undefined {
  return descendants(control.parentNode!).find((element) => element.hasAttribute("data-qa-model-id"));
}

function egressBadge(control: HTMLElement): string | undefined {
  const badge = modelBadge(control);
  return badge?.getAttribute("class") === "tag warn" ? badge.textContent?.trim().split(" · ")[0] : undefined;
}

function mockModelList(configs: Pick<LlmConfigView, "name" | "kind" | "is_default">[]): void {
  const fallback = call.getMockImplementation()!;
  call.mockImplementation(async (name, args) => name === "llm.config-list"
    ? ok({ default: configs.find((entry) => entry.is_default)?.name, configs: configs.map((entry) => ({ ...entry, config_id: `${entry.name}-id`, base_url: "https://fixture.invalid" })) })
    : fallback(name, args));
}

// REQ: LLM-002
describe("问答发送绑定屏幕上的模型目标", () => {
  const chatAt = (root: HTMLElement) => mount(QaChat, { target: root });
  const entries = [
    { label: "发送按钮", mountAt: chatAt, action: "button" },
    { label: "回车", mountAt: chatAt, action: "enter" },
    { label: "侧栏", mountAt: (root: HTMLElement) => mount(QaPanel, { target: root }), action: "button" },
    { label: "问答主页", mountAt: (root: HTMLElement) => mount(QaPage, { target: root }), action: "button" },
    { label: "重新生成", mountAt: chatAt, action: "regenerate" },
    { label: "确认重试", mountAt: chatAt, action: "confirm" },
  ] as const;
  test.each(entries)("$label 发出的目标和点击时的标记一致", async ({ mountAt, action }) => {
    if (action === "regenerate") {
      shownTurns = [originalTurn];
      const { openConversation } = await import("./qa-state.svelte");
      await openConversation(conversation.conversation_id);
    }
    const root = document.body.appendChild(document.createElement("div"));
    const surface = action === "confirm"
      ? mount(QaChat, { target: root, props: { about: { value: entity, text: "测试实体" } } })
      : mountAt(root);
    try {
      await vi.waitFor(() => expect(labeled<HTMLSelectElement>(root, "qa.model")).toBeDefined());
      const draft = labeled<HTMLTextAreaElement>(root, "qa.input");
      editValue(draft, "原题", "input");
      await tick();
      if (action === "confirm") {
        click(root, "qa.send");
        await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      }
      const key = action === "regenerate" ? "qa.retry" : action === "confirm" ? confirmKey : "qa.send";
      const label = modelBadge(button(root, key)!);
      if (action === "enter") enter(draft);
      else click(root, key);
      await vi.waitFor(() => expect(callStreaming).toHaveBeenCalledTimes(action === "confirm" ? 2 : 1));
      const name = action === "regenerate" ? "external" : "local";
      expect(qaArgs()?.expected_model).toEqual({
        config_id: `${name}-id`,
        base_url: name === "local" ? "http://localhost:54321" : "https://fixture.invalid",
        use_default: name === "local",
      });
      expect(label?.getAttribute("data-qa-model-id")).toBe(`${name}-id`);
      expect(label?.textContent).toContain(name);
      expect(label?.textContent).not.toMatch(/https?:/);
    } finally {
      await unmount(surface);
      root.remove();
    }
  });

  test.each(["", "@default"])("另一个窗口换默认配置后，%s 仍按点击时的标记核对并保留问题", async (selection) => {
    shownTurns = [{ ...originalTurn, model: { ...originalTurn.model, config_id: "local-id", config_name: "local", destination: "local" } }];
    const { openConversation } = await import("./qa-state.svelte");
    await openConversation(conversation.conversation_id);
    const local = await listenOnLoopback();
    const hosted = await listenOnLoopback();
    const { root, chat } = mountChat(null);
    try {
      await vi.waitFor(() => expect(button(root, "qa.retry")).toHaveProperty("disabled", false));
      click(root, "qa.retry");
      const draft = labeled<HTMLTextAreaElement>(root, "qa.input");
      await vi.waitFor(() => {
        expect(button(root, confirmKey)).toBeDefined();
        expect(draft.value).toBe("原题");
      });
      editValue(labeled<HTMLSelectElement>(root, "qa.model"), selection, "change");
      await tick();
      expect(modelBadge(button(root, "qa.send")!)?.getAttribute("data-qa-model-id")).toBe("local-id");
      activeDefault = "external";
      callStreaming.mockClear().mockImplementation(async (_name, args) => {
        if (args.expected_model?.config_id !== `${activeDefault}-id` && args.expected_model) {
          return { ...rejected, error: { code: "CONFLICT", message: "发送目标已变化",
            advice: { code: "qa.model_target_changed", message: "请重新核对", params: {} } } };
        }
        await fetch(hosted.url, { method: "POST", body: args.question });
        return ok();
      });
      await clickReady(root, "qa.send");
      await vi.waitFor(() => {
        expect(root.textContent).toContain("发送目标已变化");
        expect(draft.value).toBe("原题");
        expect(modelBadge(button(root, "qa.send")!)?.getAttribute("data-qa-model-id")).toBe("external-id");
      });
      expect(callStreaming).toHaveBeenCalledTimes(1);
      expect([local.count(), hosted.count()]).toEqual([0, 0]);
      await clickReady(root, "qa.send");
      await vi.waitFor(() => expect(hosted.bodies()).toEqual(["原题"]));
      expect(qaArgs()?.expected_model).toEqual({ config_id: "external-id", base_url: "https://fixture.invalid", use_default: true });
    } finally {
      await unmount(chat);
      await Promise.all([local.close(), hosted.close()]);
      root.remove();
    }
  });

  test("聚焦读取尚在途中时目标变更，补读后首次恢复发送就显示新去向", async () => {
    const { openConversation } = await import("./qa-state.svelte");
    await openConversation(conversation.conversation_id);
    const { root, chat } = mountChat(null);
    let finishFocus!: (value: unknown) => void;
    let finishRefresh!: (value: unknown) => void;
    let finishFirst!: (value: unknown) => void;
    const focus = new Promise((resolve) => { finishFocus = resolve; });
    const refresh = new Promise((resolve) => { finishRefresh = resolve; });
    const first = new Promise((resolve) => { finishFirst = resolve; });
    const changed = { ...rejected, error: { code: "CONFLICT", message: "发送目标已变化",
      advice: { code: "qa.model_target_changed", message: "请重新核对", params: {} } } };
    const receipts: string[] = [];
    let reads = 0;
    try {
      const draft = labeled<HTMLTextAreaElement>(root, "qa.input");
      editValue(draft, "原题", "input");
      await vi.waitFor(() => expect(button(root, "qa.send")).toHaveProperty("disabled", false));
      const respond = call.getMockImplementation()!;
      const stale = await respond("llm.config-list", {});
      callBackground.mockImplementation((name, args) => {
        if (name !== "llm.config-list") return respond(name, args);
        return ++reads === 1 ? focus : refresh;
      });
      callStreaming.mockImplementationOnce(() => first).mockImplementation(async (_name, args) => {
        if (args.expected_model?.config_id !== `${activeDefault}-id`) return changed;
        receipts.push(args.question);
        return ok();
      });
      click(root, "qa.send");
      expect(callStreaming).toHaveBeenCalledTimes(1);
      expect(qaArgs()?.expected_model).toMatchObject({ config_id: "local-id" });

      window.dispatchEvent(new Event("focus"));
      expect(reads).toBe(1);
      activeDefault = "external";
      const current = await respond("llm.config-list", {});
      finishFirst(changed);
      await vi.waitFor(() => expect(draft.value).toBe("原题"));
      expect(reads).toBe(1);
      expect(receipts).toEqual([]);

      finishFocus(stale);
      await vi.waitFor(() => expect(reads).toBe(2));
      expect(button(root, "qa.send")).toHaveProperty("disabled", true);
      enter(draft);
      expect(callStreaming).toHaveBeenCalledTimes(1);
      finishRefresh(current);
      await vi.waitFor(() => expect(button(root, "qa.send")).toHaveProperty("disabled", false));
      const model = labeled<HTMLSelectElement>(root, "qa.model");
      const defaultOption = Array.from(model.options).find((entry) => entry.value === "@default");
      const badge = modelBadge(button(root, "qa.send")!);
      expect(defaultOption?.textContent?.trim()).toBe(`${t("qa.model.default")} · external`);
      expect(badge?.getAttribute("data-qa-model-id")).toBe("external-id");
      expect(badge?.textContent?.trim().replace(/\s+/g, " ")).toBe(`${t("qa.egress")} · external`);
      await openConversation(conversation.conversation_id);
      await tick();
      expect(root.textContent).toContain(changed.error.message);
      expect(callStreaming).toHaveBeenCalledTimes(1);
      expect(receipts).toEqual([]);
      await clickReady(root, "qa.send");
      expect(callStreaming).toHaveBeenCalledTimes(2);
      expect(receipts).toEqual(["原题"]);
    } finally {
      finishFirst(changed);
      finishFocus(ok({ configs: [] }));
      finishRefresh(ok({ configs: [] }));
      await unmount(chat);
      root.remove();
    }
  });

  test("具名导入接入的测试按钮只能观察已发起的请求，原题只发一次", async () => {
    const { withStreamNotices: receiveNotices } = await vi.importActual<typeof import("./state.svelte")>("./state.svelte");
    streamNotices.mockImplementation(receiveNotices);
    const model = await listenOnLoopback();
    const { root, chat } = mountChat(null);
    try {
      const result = ok();
      callStreaming.mockImplementation(async (_name, args) => {
        await fetch(model.url, { method: "POST", body: args.question });
        return result;
      });
      editValue(labeled<HTMLTextAreaElement>(root, "qa.input"), "原题", "input");
      await clickReady(root, "qa.send");
      await vi.waitFor(() => expect(streamNotices).toHaveBeenCalledTimes(1));
      const request = streamNotices.mock.lastCall![0];
      expect(request).toBeInstanceOf(Promise);

      const observe = document.createElement("button");
      observe.type = "button";
      observe.textContent = "查看本次发送结果";
      const observed: Promise<unknown>[] = [];
      observe.addEventListener("click", () => { observed.push(withStreamNotices(request)); });
      root.appendChild(observe);
      observe.click();
      observe.click();

      expect(observed).toHaveLength(2);
      expect(await Promise.all(observed)).toEqual([result, result]);
      expect(callStreaming.mock.calls.map(([, args]) => args.question)).toEqual(["原题"]);
      expect(model.bodies()).toEqual(["原题"]);
    } finally {
      await unmount(chat);
      await model.close();
      root.remove();
    }
  });

  test.each(["发送按钮", "回车"] as const)("切换模型和%s在同一批事件时，等新去向显示再发送", async (entry) => {
    const { openConversation } = await import("./qa-state.svelte");
    await openConversation(conversation.conversation_id);
    const { root, chat } = mountChat(null);
    try {
      const draft = labeled<HTMLTextAreaElement>(root, "qa.input");
      editValue(draft, "原题", "input");
      await vi.waitFor(() => expect(button(root, "qa.send")).toHaveProperty("disabled", false));
      const model = labeled<HTMLSelectElement>(root, "qa.model");
      const send = () => entry === "回车" ? enter(draft) : click(root, "qa.send");
      expect(modelBadge(model)?.getAttribute("data-qa-model-id")).toBe("local-id");
      editValue(model, "external-id", "change");
      expect(modelBadge(model)?.getAttribute("data-qa-model-id")).toBe("local-id");
      send();
      expect(callStreaming).not.toHaveBeenCalled();
      expect(draft.value).toBe("原题");
      await vi.waitFor(() => {
        expect(modelBadge(model)?.getAttribute("data-qa-model-id")).toBe("external-id");
        expect(button(root, "qa.send")).toHaveProperty("disabled", false);
      });
      send();
      await vi.waitFor(() => expect(callStreaming).toHaveBeenCalledTimes(1));
      expect(qaArgs()).toMatchObject({
        question: "原题", expected_model: { config_id: modelBadge(model)?.getAttribute("data-qa-model-id") },
      });
    } finally {
      await unmount(chat);
      root.remove();
    }
  });

  test("改显示名后保留已选择目标与确认入口", async () => {
    const { root, chat } = mountChat();
    try {
      await sendOriginalQuestion(root);
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      const fallback = call.getMockImplementation()!;
      call.mockImplementation(async (command, args) => {
        const result = await fallback(command, args);
        if (command === "llm.config-list") {
          for (const config of result.data.configs) {
            if (config.config_id === "external-id") config.name = "renamed";
          }
        }
        return result;
      });
      window.dispatchEvent(new Event("focus"));
      await vi.waitFor(() => {
        expect(modelBadge(button(root, "qa.send")!)?.textContent).toContain("renamed");
        const confirmation = button(root, confirmKey);
        expect(confirmation).toBeDefined();
        expect(modelBadge(confirmation!)?.getAttribute("data-qa-model-id")).toBe("external-id");
      });
      click(root, confirmKey);
      await vi.waitFor(() => expect(callStreaming).toHaveBeenCalledTimes(2));
      expect(qaArgs()).toMatchObject({ current: true, expected_model: {
        config_id: "external-id", base_url: "https://fixture.invalid", use_default: false,
      } });
    } finally {
      await unmount(chat);
      root.remove();
    }
  });

  test("确认重试在刷新尚未完成时暂停，读失败后保留题目", async () => {
    const { root, chat } = mountChat();
    const fallback = call.getMockImplementation()!;
    let complete!: (value: unknown) => void;
    const delayed = new Promise((resolve) => { complete = resolve; });
    try {
      const { draft } = await sendOriginalQuestion(root, "");
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      call.mockImplementation((name, args) => name === "llm.config-list" ? delayed : fallback(name, args));
      window.dispatchEvent(new Event("focus"));
      await tick();
      expect(button(root, confirmKey)).toHaveProperty("disabled", true);
      click(root, confirmKey);
      enter(draft);
      expect(callStreaming).toHaveBeenCalledTimes(1);
      complete({ ok: false, error: { code: "CONFLICT", message: "读取失败" } });
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeUndefined());
      expect(draft.value).toBe("原题");
      expect(button(root, "qa.send")).toHaveProperty("disabled", true);
    } finally {
      complete(ok());
      await unmount(chat);
      root.remove();
    }
  });

  test.each(["读取失败", "仍在读取"])("模型列表%s时禁止按钮和回车发送", async (scenario) => {
    activeDefault = "external";
    const local = await listenOnLoopback();
    const hosted = await listenOnLoopback();
    const fallback = call.getMockImplementation()!;
    let complete!: (value: unknown) => void;
    const delayed = new Promise((resolve) => { complete = resolve; });
    call.mockImplementation(async (name, args) => name !== "llm.config-list" ? fallback(name, args)
      : scenario === "仍在读取" ? delayed : { ...rejected, error: { code: "CONFLICT", message: "读取失败" } });
    const unexpectedlySent: Promise<unknown>[] = [];
    callStreaming.mockImplementation((_name, args) => {
      const server = activeDefault === "external" ? hosted : local;
      const sending = fetch(server.url, { method: "POST", body: args.question }).then(() => ok());
      unexpectedlySent.push(sending);
      return sending;
    });
    const { root, chat } = mountChat(null);
    try {
      const draft = labeled<HTMLTextAreaElement>(root, "qa.input");
      editValue(draft, "原题", "input");
      await tick();
      if (scenario === "读取失败") {
        await vi.waitFor(() => expect(root.textContent).toContain("模型列表读取失败，暂不能发送"));
      }
      click(root, "qa.send");
      enter(draft);
      await vi.waitFor(() => expect(button(root, "qa.send")).toHaveProperty("disabled", true));
      expect(callStreaming).not.toHaveBeenCalled();
      expect(draft.value).toBe("原题");
      expect([local.count(), hosted.count()]).toEqual([0, 0]);
    } finally {
      complete(ok({ configs: [] }));
      await Promise.allSettled(unexpectedlySent);
      await unmount(chat);
      await Promise.all([local.close(), hosted.close()]);
      root.remove();
    }
  });
});

// REQ: ERS-005
describe("问答组件的确认重试", () => {
  // REQ: LLM-002
  test.each([
    { label: "自托管", kind: "self-hosted" },
    { label: "外部", kind: "online" },
  ] as const)("唯一的 $label 模型在收起选择器及等待确认时均显示出机标记", async ({ kind }) => {
    mockModelList([{ name: "remote", kind, is_default: true }]);
    const { root, chat } = mountChat();
    try {
      await vi.waitFor(() => expect(descendants(root).some((element) => element.tagName === "SELECT")).toBe(true));
      const model = labeled<HTMLSelectElement>(root, "qa.model");
      expect(egressBadge(model)).toBe(t("qa.egress"));
      editValue(model, "@default", "change");
      editValue(labeled<HTMLTextAreaElement>(root, "qa.input"), "原题", "input");
      await clickReady(root, "qa.send");
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      expect(qaArgs()?.config).toBe("remote");
      expect(egressBadge(model)).toBe(t("qa.egress"));
      expect(egressBadge(button(root, confirmKey)!)).toBe(t("qa.egress"));
    } finally {
      await unmount(chat);
      root.remove();
    }
  });

  // REQ: LLM-002
  test.each([
    { label: "自托管", config: "hosted" },
    { label: "外部", config: "online" },
  ])("混合配置选中 $label 模型后，收起选择器及等待确认时仍显示出机标记", async ({ config }) => {
    mockModelList([
      { name: "hosted", kind: "self-hosted", is_default: true },
      { name: "online", kind: "online", is_default: false },
    ]);
    const { root, chat } = mountChat();
    try {
      await vi.waitFor(() => expect(descendants(root).some((element) => element.tagName === "SELECT")).toBe(true));
      const model = labeled<HTMLSelectElement>(root, "qa.model");
      editValue(model, `${config}-id`, "change");
      await tick();
      expect(model.value).toBe(`${config}-id`);
      expect(egressBadge(model)).toBe(t("qa.egress"));
      await sendOriginalQuestion(root, config);
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      expect(egressBadge(model)).toBe(t("qa.egress"));
      expect(egressBadge(button(root, confirmKey)!)).toBe(t("qa.egress"));
    } finally {
      await unmount(chat);
      root.remove();
    }
  });

  // REQ: LLM-002
  test("等待确认沿用自托管原轮时，出机标记跟随原轮而非本地默认", async () => {
    shownTurns = [originalTurn];
    const { openConversation } = await import("./qa-state.svelte");
    await openConversation(conversation.conversation_id);
    const { root, chat } = mountChat();
    try {
      await vi.waitFor(() => expect(descendants(root).some((element) => element.tagName === "SELECT")).toBe(true));
      const model = labeled<HTMLSelectElement>(root, "qa.model");
      expect(egressBadge(model)).toBeUndefined();
      click(root, "qa.retry");
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      expect(qaArgs()).toMatchObject({ project: "project", conversation_id: "conversation", retry_of: originalTurn.turn_id });
      expect(egressBadge(model)).toBeUndefined();
      expect(model.parentNode?.textContent).toContain(t("llm.kind.local"));
      const confirmation = button(root, confirmKey)!;
      expect(egressBadge(confirmation)).toBe(t("qa.egress"));
      expect(modelBadge(confirmation)?.textContent).toContain("external");
      expect(modelBadge(model)?.textContent).toContain("local");
    } finally {
      await unmount(chat);
      root.remove();
    }
  });

  // REQ: LLM-002
  test.each([
    { name: "普通发送", action: "qa.send", localTarget: false },
    { name: "确认重试", action: confirmKey, localTarget: true },
  ] as const)("等本机原轮确认时，$name 标明实际发送去向", async ({ action, localTarget }) => {
    activeDefault = "external";
    const localTurn: QaTurn = { ...originalTurn, model: { ...originalTurn.model, config_id: "local-id", config_name: "local", destination: "local" } };
    shownTurns = [localTurn];
    const { openConversation } = await import("./qa-state.svelte");
    await openConversation(conversation.conversation_id);
    const { root, chat } = mountChat(null);
    const local = await listenOnLoopback();
    const hosted = await listenOnLoopback();
    try {
      callStreaming.mockImplementation(async (_name: string, args) => {
        if (args.retry_of === originalTurn.turn_id && !args.current) return rejected;
        const inherited = args.retry_of ? localTurn.model.config_name : activeDefault;
        const target = (args.config ?? inherited) === "local" ? local : hosted;
        for (const phase of ["plan", "answer"]) {
          await fetch(target.url, { method: "POST", body: JSON.stringify({ phase, question: args.question ?? originalTurn.question }) });
        }
        return ok();
      });
      await vi.waitFor(() => expect(button(root, "qa.retry")).toBeDefined());
      click(root, "qa.retry");
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      const model = labeled<HTMLSelectElement>(root, "qa.model");
      const sendBadge = egressBadge(model);
      const confirmTarget = button(root, confirmKey)?.parentNode?.textContent;
      click(root, action);
      await vi.waitFor(() => expect(local.count() + hosted.count()).toBe(2));
      expect({ local: local.count(), hosted: hosted.count() }).toEqual({ local: localTarget ? 2 : 0, hosted: localTarget ? 0 : 2 });
      const delivered = localTarget ? local.bodies() : hosted.bodies();
      expect(delivered.map((body) => JSON.parse(body).question)).toEqual([originalTurn.question, originalTurn.question]);
      if (localTarget) {
        expect(qaArgs()).toMatchObject({ retry_of: originalTurn.turn_id, current: true });
        expect(confirmTarget).toContain(t("llm.kind.local"));
      } else {
        expect(qaArgs()).toMatchObject({ project: "project", conversation_id: "conversation", question: originalTurn.question });
        expect(sendBadge).toBe(t("qa.egress"));
      }
    } finally {
      await unmount(chat);
      root.remove();
      await Promise.all([local.close(), hosted.close()]);
    }
  });

  test.each([
    { name: "改模型", config: "local", question: "原题", about: entity },
    { name: "改题", config: "external", question: "新题", about: entity },
    { name: "清实体", config: "external", question: "原题", about: undefined },
  ])("$name 后收起旧确认，从当前输入发起新请求", async ({ config, question, about }) => {
    const { root, chat } = mountChat();
    try {
      const { model, draft } = await sendOriginalQuestion(root);
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      if (config !== "external") editValue(model, `${config}-id`, "change");
      if (question !== "原题") editValue(draft, question, "input");
      if (!about) {
        const clear = descendants(root).find((element) => element.getAttribute("title") === t("qa.about.clear"));
        expect(clear).toBeDefined();
        clear!.click();
      }
      await tick();
      expect(button(root, confirmKey)).toBeUndefined();

      if (config !== "external" || question !== "原题") {
        if (config !== "external") editValue(model, "external-id", "change");
        else editValue(draft, "原题", "input");
        await tick();
        expect(Boolean(button(root, confirmKey)), "恢复原输入后不能恢复旧确认").toBe(false);
        if (config !== "external") editValue(model, `${config}-id`, "change");
        else editValue(draft, question, "input");
        await tick();
      }
      expect(root.textContent).not.toContain(rejected.error.message);
      expect(callStreaming).toHaveBeenCalledTimes(1);

      await clickReady(root, "qa.send");
      await vi.waitFor(() => expect(callStreaming).toHaveBeenCalledTimes(2));
      expect(qaArgs()).toMatchObject({
        project: "project", conversation_id: "conversation", config, question, ...(about ? { about } : {}),
      });
      if (about) await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      else expect(button(root, confirmKey)).toBeUndefined();
    } finally {
      await unmount(chat);
      root.remove();
    }
  });

  test.each(["题目", "模型"] as const)("回包前改%s，立即丢弃旧凭据和确认指引，到期后只保留编号说明", async (field) => {
    vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    const { qa } = await import("./qa-state.svelte");
    let reply!: (outcome: typeof splitWithNumbers) => void;
    callStreaming.mockReturnValueOnce(new Promise((resolve) => { reply = resolve; }));
    const { root, chat } = mountChat();
    try {
      const { model, draft } = await sendOriginalQuestion(root);
      if (field === "题目") editValue(draft, "新题", "input");
      else editValue(model, "local-id", "change");
      await tick();
      reply(splitWithNumbers);
      await vi.waitFor(() => expect(qa.requestFailure?.error.code).toBe("ENTITY_ID_SPLIT"));
      const savedOnReply = qa.requestFailure?.error.advice?.params?.current_confirmation;
      const advisedOnReply = root.textContent?.includes("确认重试");
      await vi.advanceTimersByTimeAsync(5 * 60_000 + 2000);
      expect(qa.requestFailure?.error.advice?.params?.current_confirmation).toBeUndefined();
      expect(savedOnReply).toBeUndefined();
      expect(advisedOnReply).toBe(false);
      expect(qa.requestFailure?.retry).toBeUndefined();
      expect(draft.value).toBe(field === "题目" ? "新题" : "原题");
      expect(root.textContent).not.toContain("确认重试");
      for (const id of [entity.id, currentEntityId, successorEntityId]) expect(root.textContent).toContain(id);
      expect(button(root, confirmKey)).toBeUndefined();
      expect(callStreaming).toHaveBeenCalledTimes(1);
    } finally {
      await unmount(chat);
      root.remove();
      vi.useRealTimers();
    }
  });

  test("另一个窗口换默认配置后收起旧确认，从新请求取得凭据", async () => {
    const { root, chat } = mountChat();
    try {
      await sendOriginalQuestion(root, "");
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      activeDefault = "external";
      window.dispatchEvent(new Event("focus"));
      await vi.waitFor(() => expect(Boolean(button(root, confirmKey)), "其他窗口改了实际默认模型").toBe(false));
      expect(callStreaming).toHaveBeenCalledTimes(1);
      const fresh = structuredClone(rejected);
      fresh.error.advice.params.current_confirmation = "B".repeat(74) + "A";
      callStreaming.mockResolvedValueOnce(fresh).mockResolvedValueOnce(ok());
      click(root, "qa.send");
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      click(root, confirmKey);
      await vi.waitFor(() => expect(callStreaming).toHaveBeenCalledTimes(3));
      expect(qaArgs()).toMatchObject({ about: entity, current: true, current_confirmation: "B".repeat(74) + "A" });
    } finally {
      await unmount(chat);
      root.remove();
    }
  });

  test("原轮使用自托管，改选应用默认后重新生成和确认走本地", async () => {
    shownTurns = [originalTurn];
    const { openConversation } = await import("./qa-state.svelte");
    await openConversation(conversation.conversation_id);
    const { root, chat } = mountChat();
    const local = await listenOnLoopback();
    const hosted = await listenOnLoopback();
    try {
      callStreaming.mockImplementation(async (_name: string, args) => {
        if (args.retry_of !== originalTurn.turn_id) throw new Error("需要继承原轮的实体锚点");
        if (!args.current) return rejected;
        const target = args.config === "local" ? local : hosted;
        for (const phase of ["plan", "answer"]) {
          await fetch(target.url, { method: "POST", body: phase });
        }
        return ok();
      });
      await vi.waitFor(() => expect(button(root, "qa.retry")).toBeDefined());
      const model = labeled<HTMLSelectElement>(root, "qa.model");
      editValue(model, "external-id", "change");
      await clickReady(root, "qa.retry");
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      const defaultOption = Array.from(model.options).find((option) => option.textContent?.includes(t("qa.model.default")));
      expect(defaultOption).toBeDefined();
      editValue(model, defaultOption!.value, "change");
      await tick();
      expect(button(root, confirmKey)).toBeUndefined();
      await clickReady(root, "qa.retry");
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      click(root, confirmKey);
      await vi.waitFor(() => expect(local.count() + hosted.count()).toBe(2));
      expect({ local: local.count(), selfHosted: hosted.count() }).toEqual({ local: 2, selfHosted: 0 });
      expect(qaArgs()).toMatchObject({ retry_of: originalTurn.turn_id, config: "local", current: true, current_confirmation: credential });
    } finally {
      await unmount(chat);
      root.remove();
      await Promise.all([local.close(), hosted.close()]);
    }
  });
});

// REQ: SEC-006
test("待确认只做后台读取，凭据到期后停止轮询", async () => {
  vi.useFakeTimers({ toFake: ["performance", "setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
  const { root, chat } = mountChat();
  try {
    const { qa } = await import("./qa-state.svelte");
    callStreaming.mockResolvedValueOnce(splitWithNumbers);
    const { draft } = await sendOriginalQuestion(root, "");
    await vi.waitFor(() => expect(button(root, confirmKey)).toHaveProperty("disabled", false));
    expect(qa.requestFailure?.error.advice?.params?.current_confirmation).toBeUndefined();
    call.mockClear();
    callBackground.mockClear();
    await vi.advanceTimersByTimeAsync(2000);
    expect(call.mock.calls.filter(([name]) => name === "llm.config-list")).toHaveLength(0);
    expect(callBackground).toHaveBeenCalledWith("llm.config-list", {});
    await vi.advanceTimersByTimeAsync(5 * 60_000);
    const reads = callBackground.mock.calls.length;
    await vi.advanceTimersByTimeAsync(26 * 60_000);
    expect(callBackground).toHaveBeenCalledTimes(reads);
    expect(button(root, confirmKey)).toBeUndefined();
    expect(root.textContent).toContain("确认已到期，请重新发起");
    expect(root.textContent).not.toContain("确认重试");
    expect(qa.requestFailure?.retry).toBeUndefined();
    expect(qa.requestFailure?.error.advice?.params?.current_confirmation).toBeUndefined();
    for (const id of [entity.id, currentEntityId, successorEntityId]) expect(root.textContent).toContain(id);
    expect(draft.value).toBe("原题");
    expect(callStreaming).toHaveBeenCalledTimes(1);
  } finally {
    await unmount(chat);
    root.remove();
    vi.useRealTimers();
  }
});

// REQ: LLM-002
test("聚焦读取在途时合并后续聚焦，补读一次再显示最新模型", async () => {
  const { root, chat } = mountChat(null);
  let finishFocus!: (result: unknown) => void;
  let finishRefresh!: (result: unknown) => void;
  const focus = new Promise((resolve) => { finishFocus = resolve; });
  const refresh = new Promise((resolve) => { finishRefresh = resolve; });
  let reads = 0;
  try {
    const draft = labeled<HTMLTextAreaElement>(root, "qa.input");
    editValue(draft, "原题", "input");
    await vi.waitFor(() => expect(button(root, "qa.send")).toHaveProperty("disabled", false));
    expect(modelBadge(button(root, "qa.send")!)?.getAttribute("data-qa-model-id")).toBe("local-id");
    const respond = call.getMockImplementation()!;
    const stale = await respond("llm.config-list", {});
    callBackground.mockImplementation((name, args) => {
      if (name !== "llm.config-list") return respond(name, args);
      return ++reads === 1 ? focus : refresh;
    });
    window.dispatchEvent(new Event("focus"));
    activeDefault = "external";
    const current = await respond("llm.config-list", {});
    window.dispatchEvent(new Event("focus"));
    window.dispatchEvent(new Event("focus"));
    expect(reads).toBe(1);

    finishFocus(stale);
    await vi.waitFor(() => expect(reads).toBe(2));
    expect(button(root, "qa.send")).toHaveProperty("disabled", true);
    enter(draft);
    expect(callStreaming).not.toHaveBeenCalled();
    finishRefresh(current);
    await vi.waitFor(() => expect(button(root, "qa.send")).toHaveProperty("disabled", false));
    expect(modelBadge(button(root, "qa.send")!)?.getAttribute("data-qa-model-id")).toBe("external-id");
    expect(draft.value).toBe("原题");
    expect(reads).toBe(2);
    expect(callStreaming).not.toHaveBeenCalled();
  } finally {
    finishFocus(ok({ configs: [] }));
    finishRefresh(ok({ configs: [] }));
    await unmount(chat);
    root.remove();
  }
});

// REQ: LLM-002
test("两秒的定时刷新串行等待 2.5 秒的读取，凭据有效时可以确认发送", async () => {
  vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
  const { root, chat } = mountChat();
  try {
    await sendOriginalQuestion(root, "");
    await vi.waitFor(() => expect(button(root, confirmKey)).toHaveProperty("disabled", false));
    const respond = call.getMockImplementation()!;
    let total = 0;
    let inflight = 0;
    let parallel = 0;
    call.mockImplementation(async (name, args) => {
      if (name !== "llm.config-list") return respond(name, args);
      total += 1;
      parallel = Math.max(parallel, ++inflight);
      await new Promise((resolve) => setTimeout(resolve, 2500));
      inflight -= 1;
      return respond(name, args);
    });
    await vi.advanceTimersByTimeAsync(4000);
    expect([total, parallel]).toEqual([1, 1]);
    expect(button(root, confirmKey)).toHaveProperty("disabled", true);
    await vi.advanceTimersByTimeAsync(600);
    await clickReady(root, confirmKey);
    expect(callStreaming).toHaveBeenCalledTimes(2);
    expect(qaArgs()).toMatchObject({
      expected_model: { config_id: "local-id" }, current: true, current_confirmation: credential,
    });
  } finally {
    await unmount(chat);
    root.remove();
    vi.useRealTimers();
  }
});

// REQ: SEC-006
// REQ: LLM-002
test("首读超时后可由用户主动重读，旧回包不能更改已核实的去向", async () => {
  vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
  const respond = call.getMockImplementation()!;
  let completeFirst!: (value: unknown) => void;
  const hanging = new Promise((resolve) => { completeFirst = resolve; });
  let reads = 0;
  call.mockImplementation((name, args) =>
    name === "llm.config-list" && ++reads === 1 ? hanging : respond(name, args));
  const { root, chat } = mountChat(null);
  try {
    const draft = labeled<HTMLTextAreaElement>(root, "qa.input");
    editValue(draft, "原题", "input");
    await vi.advanceTimersByTimeAsync(12_000);
    expect(button(root, "qa.model.refresh")).toBeDefined();
    expect(button(root, "qa.send")).toHaveProperty("disabled", true);
    enter(draft);
    expect(callStreaming).not.toHaveBeenCalled();
    expect(reads).toBe(1);
    call.mockClear();
    click(root, "qa.model.refresh");
    await vi.waitFor(() => expect(button(root, "qa.send")).toHaveProperty("disabled", false));
    expect(call).toHaveBeenCalledWith("llm.config-list", {});
    expect(reads).toBe(2);
    completeFirst(ok({ configs: [] }));
    await tick();
    expect(modelBadge(button(root, "qa.send")!)?.getAttribute("data-qa-model-id")).toBe("local-id");
    expect(draft.value).toBe("原题");
  } finally {
    completeFirst(ok({ configs: [] }));
    await unmount(chat);
    root.remove();
    vi.useRealTimers();
  }
});

async function listenOnLoopback() {
  const module = "node:http";
  type Request = {
    on(event: "data", handler: (bytes: Uint8Array) => void): void;
    on(event: "end", handler: () => void): void;
  };
  const { createServer } = await import(/* @vite-ignore */ module) as {
    createServer(handler: (request: Request, response: { end(): void }) => void): {
      listen(port: number, host: string, callback: () => void): void;
      address(): { port: number };
      close(callback: () => void): void;
    };
  };
  const bodies: string[] = [];
  const server = createServer((request, response) => {
    const decoder = new TextDecoder();
    let body = "";
    request.on("data", (bytes) => { body += decoder.decode(bytes, { stream: true }); });
    request.on("end", () => {
      bodies.push(body + decoder.decode());
      response.end();
    });
  });
  const host = "127.0.0.1";
  await new Promise<void>((resolve) => server.listen(0, host, resolve));
  return { url: `http://${host}:${server.address().port}`, count: () => bodies.length, bodies: () => bodies,
    close: () => new Promise<void>((resolve) => server.close(resolve)) };
}

function setExportValues(root: Node, checked: boolean): void {
  const checkbox = descendants(root).find((element) => element.getAttribute("type") === "checkbox"
    && element.parentNode?.textContent?.includes(t("findings.export.values"))) as HTMLInputElement | undefined;
  if (!checkbox) throw new Error(`没有控件：${t("findings.export.values")}`);
  checkbox.checked = checked;
  checkbox.dispatchEvent(new Event("change", { bubbles: true }));
}

function exportCalls() { return call.mock.calls.filter(([name]) => name === "finding.export"); }

// REQ: ERS-005
test.each(["同一对话详情", "更早的对话"] as const)("过期换发后%s回包仍保留提示和一次确认", async (read) => {
  vi.useFakeTimers({ toFake: ["performance", "setTimeout", "clearTimeout"] });
  const replacement = "B".repeat(74) + "A";
  const renewed = { ...splitWithNumbers, error: {
    code: "CONFLICT", message: "确认已过期，请重新确认", hint: splitWithNumbers.error.message,
    advice: { ...splitWithNumbers.error.advice, code: "entity.confirmation_rejected", params: {
      ...splitWithNumbers.error.advice.params, confirmation_reason: "expired", current_confirmation: replacement,
      current_confirmation_deadline_ms: 307_000,
    } },
  } };
  const answered: QaTurn = { ...originalTurn, turn_id: "answered", status: "completed" };
  const older = { ...conversation, conversation_id: "older", title: "较早的会话" };
  const { qa } = await import("./qa-state.svelte");
  const fallback = call.getMockImplementation()!;
  let finishRead!: (value: unknown) => void;
  const heldRead = new Promise((resolve) => { finishRead = resolve; });
  let finishConfirm!: (value: unknown) => void;
  const heldConfirm = new Promise((resolve) => { finishConfirm = resolve; });
  let held = false;
  let holdNextRead = false;
  let startedAt = 0;
  shownTurns = [originalTurn];
  call.mockImplementation((name, args) => {
    if (holdNextRead && name === (read === "同一对话详情" ? "qa.show" : "qa.list")) {
      holdNextRead = false;
      held = true;
      return heldRead;
    }
    return name === "qa.list" ? ok({ conversations: [conversation], next_cursor: "page2" }) : fallback(name, args);
  });
  callStreaming.mockImplementationOnce(async () => {
    startedAt = performance.now();
    return splitWithNumbers;
  }).mockImplementationOnce(() => heldConfirm).mockImplementationOnce(async () => {
    shownTurns = [originalTurn, answered];
    return ok(answered);
  });
  const root = document.body.appendChild(document.createElement("div"));
  const page = mount(QaPage, { target: root });
  try {
    await clickReady(root, "qa.retry");
    await vi.waitFor(() => expect(button(root, confirmKey)).toHaveProperty("disabled", false));
    await vi.advanceTimersByTimeAsync(startedAt + 295_000 - performance.now());
    await clickReady(root, confirmKey);
    expect(callStreaming).toHaveBeenCalledTimes(2);
    expect(qaArgs()?.current_confirmation).toBe(credential);

    holdNextRead = true;
    if (read === "同一对话详情") conversationButton(root, conversation.title)!.click();
    else click(root, "qa.list.more");
    expect(held).toBe(true);
    await vi.advanceTimersByTimeAsync(startedAt + 302_000 - performance.now());
    finishConfirm(renewed);
    await vi.waitFor(() => expect(root.textContent).toContain(renewed.error.message));
    expect(button(root, confirmKey)).toHaveProperty("disabled", false);

    const title = "同一对话的最新详情";
    finishRead(read === "同一对话详情"
      ? ok({ conversation: { ...conversation, title }, turns: [originalTurn] }) : ok({ conversations: [older] }));
    await vi.waitFor(() => expect(root.textContent).toContain(read === "同一对话详情" ? title : older.title));
    expect(root.textContent).toContain(renewed.error.message);
    expect(root.textContent).toContain(currentEntityId);
    expect(callStreaming).toHaveBeenCalledTimes(2);
    await clickReady(root, confirmKey);
    await vi.waitFor(() => expect(qa.turns).toContainEqual(answered));
    expect(callStreaming).toHaveBeenCalledTimes(3);
    expect(qaArgs()).toMatchObject({ retry_of: originalTurn.turn_id, current: true, current_confirmation: replacement });
  } finally {
    finishRead(ok({ conversations: [] }));
    finishConfirm(renewed);
    await unmount(page);
    root.remove();
    vi.useRealTimers();
  }
});

// REQ: ERS-005
test("首次拆分说明和读取错误可同时显示，切换对话清除待确认项", async () => {
  const fallback = call.getMockImplementation()!;
  const other = { ...conversation, conversation_id: "other", title: "另一条对话" };
  let failRead = false;
  const readError = "对话详情暂不可读";
  shownTurns = [originalTurn];
  call.mockImplementation((name, args) => {
    if (name === "qa.list") return ok({ conversations: [conversation, other] });
    if (name === "qa.show" && args.conversation_id === other.conversation_id) return ok({ conversation: other, turns: [] });
    if (name === "qa.show" && failRead) return { ok: false, error: { code: "CONFLICT", message: readError } };
    return fallback(name, args);
  });
  callStreaming.mockResolvedValueOnce(splitWithNumbers);
  const root = document.body.appendChild(document.createElement("div"));
  const page = mount(QaPage, { target: root });
  try {
    await clickReady(root, "qa.retry");
    await vi.waitFor(() => expect(button(root, confirmKey)).toHaveProperty("disabled", false));
    failRead = true;
    conversationButton(root, conversation.title)!.click();
    await vi.waitFor(() => expect(root.textContent).toContain(readError));
    expect(root.textContent).toContain(splitWithNumbers.error.message);
    expect(button(root, confirmKey)).toBeDefined();
    failRead = false;
    conversationButton(root, conversation.title)!.click();
    await vi.waitFor(() => expect(root.textContent).not.toContain(readError));
    expect(root.textContent).toContain(splitWithNumbers.error.message);
    expect(button(root, confirmKey)).toBeDefined();

    conversationButton(root, other.title)!.click();
    const { qa } = await import("./qa-state.svelte");
    await vi.waitFor(() => expect(qa.conversation?.conversation_id).toBe(other.conversation_id));
    expect(qa.requestFailure).toBeNull();
    expect(root.textContent).not.toContain(splitWithNumbers.error.message);
    expect(button(root, confirmKey)).toBeUndefined();
    expect(callStreaming).toHaveBeenCalledTimes(1);
  } finally {
    await unmount(page);
    root.remove();
  }
});

// REQ: LLM-007
test("真实问答发送出口把流式 started 转发到当前轮一次", async () => {
  const stream = await import("./qa");
  const apply = vi.spyOn(stream, "applyEvent");
  const { qa } = await import("./qa-state.svelte");
  const started = { type: "started", project_id: "project", conversation_id: "conversation", turn_id: "streamed", seq: 1 } as const;
  let finish!: (value: unknown) => void;
  const held = new Promise((resolve) => { finish = resolve; });
  callStreaming.mockImplementationOnce((_name, _args, onmessage) => {
    onmessage(started);
    return held;
  });
  const { root, chat } = mountChat();
  try {
    await sendOriginalQuestion(root, "");
    expect(apply).toHaveBeenCalledTimes(1);
    expect(apply).toHaveBeenCalledWith(expect.objectContaining({ turn_id: null }), started);
    expect(qa.live).toMatchObject({ turn_id: "streamed", seq: 1 });
    finish(ok());
    await vi.waitFor(() => expect(qa.live).toBeNull());
  } finally {
    finish(ok());
    await unmount(chat);
    root.remove();
    apply.mockRestore();
  }
});

// REQ: ERS-005
test.each(["问答", "导出"] as const)("核心拒绝过期的%s确认，当次提示且再确认一次即完成", async (command) => {
  const replacement = "B".repeat(74) + "A";
  const expired = { ...splitWithNumbers, error: {
    code: "CONFLICT", message: "确认已过期，请重新确认",
    hint: splitWithNumbers.error.message,
    advice: { code: "entity.confirmation_rejected", message: "确认已过期，请重新确认", params: {
      ...splitWithNumbers.error.advice.params, confirmation_reason: "expired", current_confirmation: replacement,
    } },
  } };
  const answered: QaTurn = { ...originalTurn, turn_id: "answered", status: "completed" };
  const { qa } = await import("./qa-state.svelte");
  const requests = () => command === "问答" ? callStreaming.mock.calls : exportCalls();
  const respond = call.getMockImplementation()!;
  let completed = 0;
  function outcome(args: { current?: boolean; current_confirmation?: string }) {
    if (!args.current) return splitWithNumbers;
    if (args.current_confirmation === credential) return expired;
    expect(args.current_confirmation).toBe(replacement);
    completed += 1;
    if (command === "导出") return ok({ items: 1, with_values: true });
    shownTurns = [answered];
    return ok(answered);
  }
  const root = document.body.appendChild(document.createElement("div"));
  let component;
  try {
    if (command === "问答") {
      callStreaming.mockImplementation(async (_name, args) => outcome(args));
      component = mount(QaChat, { target: root, props: { about: { value: entity, text: "原实体" } } });
      await sendOriginalQuestion(root, "");
    } else {
      call.mockImplementation(async (name, args) => name === "finding.export" ? outcome(args) : respond(name, args));
      component = mount(Findings, { target: root });
      click(root, "findings.export");
      await tick();
      click(root, "findings.export.run");
    }
    await clickReady(root, confirmKey);
    await vi.waitFor(() => expect(root.textContent).toContain("确认已过期，请重新确认"));
    expect(completed).toBe(0);
    expect(requests()).toHaveLength(2);
    for (const id of [entity.id, currentEntityId, successorEntityId]) expect(root.textContent).toContain(id);
    expect(root.textContent).not.toContain(credential);
    expect(root.textContent).not.toContain(replacement);
    if (command === "问答") {
      expect(qa.requestFailure?.retry?.credential).toBe(replacement);
      expect(qa.requestFailure?.error.advice?.params?.current_confirmation).toBeUndefined();
      expect(labeled<HTMLTextAreaElement>(root, "qa.input").value).toBe("原题");
    }
    await clickReady(root, confirmKey);
    await vi.waitFor(() => {
      if (command === "问答") expect(qa.turns).toContainEqual(answered);
      else expect(button(root, "findings.export.run")).toBeUndefined();
    });
    expect(completed).toBe(1);
    expect(button(root, confirmKey)).toBeUndefined();
    const args = requests().map(([, params]) => params);
    expect(args).toEqual([args[0], { ...args[0], current: true, current_confirmation: credential },
      { ...args[0], current: true, current_confirmation: replacement }]);
    expect(args[0]).not.toHaveProperty("current_confirmation");
  } finally {
    if (component) await unmount(component);
    root.remove();
  }
});

// REQ: ERS-005
describe.each(["问答", "导出"] as const)("%s使用核心签发的截止时刻", (command) => {
  test.each(["交付延迟六秒", "系统回拨一秒", "收到时已过期", "休眠后可见", "休眠后聚焦", "计时器提前触发"] as const)(
    "%s也会保留编号并清除确认，无需点击", async (scenario) => {
      vi.useFakeTimers({ toFake: ["Date", "performance", "setTimeout", "clearTimeout"] });
      const monotonicNow = performance.now.bind(performance);
      const clock = vi.spyOn(performance, "now");
      const issueAfter = 1250;
      const delivery = scenario === "收到时已过期" ? 300_001 : scenario === "交付延迟六秒" ? 6000 : 0;
      let dispatchedAt = 0;
      const reply = () => {
        dispatchedAt = monotonicNow();
        return new Promise((resolve) => setTimeout(() => {
          const issued = { ...splitWithNumbers, error: { ...splitWithNumbers.error, advice: {
            ...splitWithNumbers.error.advice, params: { ...splitWithNumbers.error.advice.params,
              current_confirmation_deadline_ms: issueAfter + 300_000,
            },
          } } };
          if (delivery) setTimeout(() => resolve(issued), delivery);
          else resolve(issued);
        }, issueAfter));
      };
      const root = document.body.appendChild(document.createElement("div"));
      const respond = call.getMockImplementation()!;
      let component;
      const requests = () => command === "问答" ? callStreaming.mock.calls : exportCalls();
      try {
        if (command === "问答") {
          callStreaming.mockImplementation(reply);
          component = mount(QaChat, { target: root, props: { about: { value: entity, text: "原实体" } } });
          await sendOriginalQuestion(root, "");
        } else {
          call.mockImplementation((name, args) => name === "finding.export" ? reply() : respond(name, args));
          component = mount(Findings, { target: root });
          click(root, "findings.export");
          await tick();
          click(root, "findings.export.run");
          await vi.waitFor(() => expect(requests()).toHaveLength(1));
        }
        const advanceTo = (offset: number) => vi.advanceTimersByTimeAsync(dispatchedAt + offset - monotonicNow());
        await advanceTo(issueAfter + delivery);
        if (scenario !== "收到时已过期") {
          expect(button(root, confirmKey)).toBeDefined();
          if (scenario === "系统回拨一秒") {
            await advanceTo(60_000);
            vi.setSystemTime(Date.now() - 1000);
          }
          if (scenario === "休眠后可见" || scenario === "休眠后聚焦") {
            clock.mockReturnValue(dispatchedAt + issueAfter + 300_001);
            if (scenario === "休眠后可见") document.dispatchEvent(new Event("visibilitychange"));
            else window.dispatchEvent(new Event("focus"));
          } else if (scenario === "计时器提前触发") {
            clock.mockImplementation(() => monotonicNow() - 1000);
            await advanceTo(issueAfter + 300_000);
            expect(button(root, confirmKey)).toBeDefined();
            await advanceTo(issueAfter + 301_001);
          } else {
            await advanceTo(issueAfter + 299_999);
            expect(button(root, confirmKey)).toBeDefined();
            await advanceTo(issueAfter + 300_000);
          }
        }
        await tick();
        expect(Boolean(button(root, confirmKey)), "到期后不再显示确认按钮").toBe(false);
        expect(root.textContent).toContain("确认已到期，请重新发起");
        for (const id of [entity.id, currentEntityId, successorEntityId]) expect(root.textContent).toContain(id);
        expect(requests()).toHaveLength(1);
        if (command === "问答") {
          const { qa } = await import("./qa-state.svelte");
          expect(qa.requestFailure?.retry).toBeUndefined();
          expect(qa.requestFailure?.error.advice?.params?.current_confirmation).toBeUndefined();
          expect(labeled<HTMLTextAreaElement>(root, "qa.input").value).toBe("原题");
        }
      } finally {
        if (component) await unmount(component);
        root.remove();
        clock.mockRestore();
        vi.useRealTimers();
      }
    },
  );
});

// REQ: ERS-005
describe("发现页的导出确认", () => {
  test.each(["计时器到期", "休眠期间越过期限"] as const)("%s后点击不能提交过期导出凭据", async (mode) => {
    vi.useFakeTimers({ toFake: ["performance", "setTimeout", "clearTimeout"] });
    const clock = vi.spyOn(performance, "now");
    const respond = call.getMockImplementation()!;
    call.mockImplementation((name, args) =>
      name === "finding.export" ? Promise.resolve(splitWithNumbers) : respond(name, args));
    const root = document.body.appendChild(document.createElement("div"));
    const page = mount(Findings, { target: root });
    try {
      click(root, "findings.export");
      await tick();
      click(root, "findings.export.run");
      await vi.waitFor(() => expect(button(root, confirmKey)).toHaveProperty("disabled", false));
      const retry = button(root, confirmKey)!;
      if (mode === "计时器到期") {
        await vi.advanceTimersByTimeAsync(5 * 60_000 + 1);
        expect(button(root, confirmKey)).toBeUndefined();
      } else {
        // 模拟已越过单调截止时刻，定时回调还没执行。
        clock.mockReturnValue(performance.now() + 5 * 60_000 + 1);
        expect(button(root, confirmKey)).toBe(retry);
      }
      retry.click();
      await tick();
      expect(exportCalls()).toHaveLength(1);
      expect(button(root, confirmKey)).toBeUndefined();
      expect(root.textContent).toContain("确认已到期，请重新发起");
      expect(root.textContent).not.toContain("确认重试");
      for (const id of [entity.id, currentEntityId, successorEntityId]) expect(root.textContent).toContain(id);
    } finally {
      await unmount(page);
      root.remove();
      clock.mockRestore();
      vi.useRealTimers();
    }
  });

  test("取消包含原值使旧确认失效，恢复选项也不会恢复旧确认", async () => {
    const root = document.body.appendChild(document.createElement("div"));
    const page = mount(Findings, { target: root });
    try {
      click(root, "findings.export");
      await tick();
      click(root, "findings.export.run");
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      expect(exportCalls()).toEqual([["finding.export", { project: "project", out: "example.csv", entity: entity.id }]]);

      setExportValues(root, false);
      await tick();
      expect(button(root, confirmKey)).toBeUndefined();
      setExportValues(root, true);
      await tick();
      expect(Boolean(button(root, confirmKey)), "恢复包含原值后不能恢复旧确认").toBe(false);
      expect(exportCalls()).toHaveLength(1);

      setExportValues(root, false);
      await tick();
      click(root, "findings.export.run");
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      expect(exportCalls().at(-1)).toEqual(["finding.export", { project: "project", out: "example.csv", entity: entity.id, without_values: true }]);
      click(root, confirmKey);
      await vi.waitFor(() => expect(exportCalls()).toHaveLength(3));
      expect(exportCalls().at(-1)).toEqual(["finding.export", { project: "project", out: "example.csv", entity: entity.id,
        without_values: true, current: true, current_confirmation: credential }]);
    } finally {
      await unmount(page);
      root.remove();
    }
  });

  test("改筛选使旧确认失效，重新导出使用当前筛选", async () => {
    const root = document.body.appendChild(document.createElement("div"));
    const page = mount(Findings, { target: root });
    try {
      click(root, "findings.export");
      await tick();
      click(root, "findings.export.run");
      await vi.waitFor(() => expect(button(root, confirmKey)).toBeDefined());
      const checkbox = descendants(root).find((element) => element.getAttribute("type") === "checkbox"
        && element.parentNode?.textContent?.includes(t("findings.filter.model_only"))) as HTMLInputElement | undefined;
      expect(checkbox).toBeDefined();
      checkbox!.checked = true;
      checkbox!.dispatchEvent(new Event("change", { bubbles: true }));
      await tick();
      expect(button(root, confirmKey)).toBeUndefined();
      expect(exportCalls()).toHaveLength(1);
      click(root, "findings.export.run");
      await vi.waitFor(() => expect(exportCalls()).toHaveLength(2));
      expect(exportCalls().at(-1)).toEqual(["finding.export", { project: "project", out: "example.csv", entity: entity.id, model_only: true }]);
    } finally {
      await unmount(page);
      root.remove();
    }
  });
});
