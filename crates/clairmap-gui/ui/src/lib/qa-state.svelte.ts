// 问答的共享状态：问答页与问答面板（Ctrl+J）是同一份对话（gui.md 第 6.18 节）。
// 只认当前项目：切换项目时整份丢掉，旧项目的流事件按项目 ID 丢弃（applyEvent 也会丢）。
// 问题只在发送那一刻交给核心（`params.question`），随即清空输入；不存进任何持久的地方。

import type { DocTarget, Route } from "./state.svelte";
import { app, available, availableAll, call, cancelCall, hasProjectOutput, navigate, projectArchived, pushNotice, setInspectorOpen, withProject } from "./state.svelte";
import type { Outcome } from "./ipc";
import { confirmationKey, currentConfirmation } from "./notices";
import { t } from "./i18n";
import { applyEvent, isTurn, liveTurn, mergeTurns, type LiveTurn, type QaAbout, type QaAskParams, type QaConversation, type QaModelTarget, type QaStreamEvent, type QaTerminal, type QaTurn, type SourceLocation } from "./qa";
import { coreSource, mockSource, QA_COMMANDS, type MockSample, type QaSource } from "./qa-source";
import type { DocDetail, DocList, LocateWindow } from "./commands";

type Failure = NonNullable<Outcome<unknown>["error"]> | null;
type AskRequest = {
  question: string;
  retry_of?: string;
  about?: QaAbout;
  config?: string;
  inheritedConfigId?: string;
  expected_model: QaModelTarget;
  current_confirmation?: string;
};
type QaComposer = { owner: symbol; question: string; about?: QaAbout; config?: string; selection: string };
type DispatchOptions = { expectedModel: QaModelTarget; refreshTarget: () => Promise<void> };
type DisplayedComposer = Omit<QaComposer, "owner"> & DispatchOptions & { clearDraft: () => void };
type ReadDisplay = (inheritedConfigId?: string) => DisplayedComposer | undefined;
type SendIntent = { kind: "ask" } | { kind: "regenerate"; turnId: string } | { kind: "confirm" };
type SendQuestion = (params: QaAskParams, onEvent: (event: QaStreamEvent) => void, token: string) => Promise<Outcome<QaTurn | QaTerminal>>;
// 与核心签发的凭据有效期一致。核心仍以签发时间为准。
const currentConfirmationLifetimeMs = 5 * 60_000;

const displays = new Map<symbol, { project: string | null; read: ReadDisplay }>();

/** 由画出去向标记的组件注册，发送时再读该组件的标记和输入。 */
export function registerQaDisplay(owner: symbol, read: ReadDisplay): () => void {
  displays.set(owner, { project: app.currentId, read });
  return () => { displays.delete(owner); };
}

export const qa = $state({
  project: null as string | null,
  conversations: [] as QaConversation[],
  listCursor: undefined as string | undefined,
  listLoaded: false,
  current: null as string | null,
  conversation: null as QaConversation | null,
  turns: [] as QaTurn[],
  turnsCursor: undefined as string | undefined,
  live: null as LiveTurn | null,
  token: null as string | null,
  /** 发出去被拒（没开始）的题目放回输入框（“保留题目”）。 */
  restore: null as Pick<QaComposer, "owner" | "question"> | null,
  currentRetry: null as { project: string; conversation: string; owner: symbol; key: string; request: AskRequest; credential: string; expiresAt: number } | null,
  error: null as Failure,
  busy: false,
  /** 点开引用后核心说已失效的：轮 ID + 引用 ID。 */
  gone: {} as Record<string, true>,
  panel: false,
  /** 就地入口带来的“关于”（阅读器的“问这份资料”、实体与关系详情的“问模型”），面板拿走后清空。 */
  pendingAbout: null as { value: QaAbout; text: string } | null,
  /** 命令框“问模型：……”带来的题目：放进输入框（不直接发，可以改、可以选模型），拿走后清空。 */
  pendingQuestion: null as string | null,
  /** 点开的引用：核心给了原文窗口时，先在那一轮下面显示原文，再由用户决定要不要去阅读器。 */
  preview: null as { turn: string; citation: string; window: LocateWindow; location: SourceLocation; source?: string } | null,
});

let mock: ReturnType<typeof mockSource> | null = null;
let confirmationOwner: symbol | undefined;
let confirmationRevision = 0;
let draftRevision = 0;
let activeRequest: symbol | undefined;

export function invalidateCurrentRetry(owner = confirmationOwner, change: "draft" | "selection" | "scope" = "draft"): void {
  if (confirmationOwner !== owner) {
    return;
  }
  confirmationRevision += 1;
  if (change !== "selection") {
    draftRevision += 1;
    qa.restore = null;
  }
  if (change === "scope") activeRequest = undefined;
  if (qa.currentRetry) {
    qa.currentRetry = null;
    qa.error = null;
  }
}

export function expireCurrentRetry(owner: symbol): void {
  const pending = qa.currentRetry;
  if (!pending || pending.owner !== owner || Date.now() < pending.expiresAt) return;
  qa.currentRetry = null;
  const error = qa.error;
  if (!error || currentConfirmation(error) !== pending.credential) return;

  // 用结构化编号继续说明拆分情况，同时替换原来的确认指引。
  const params = error.advice?.params;
  const requested = params?.requested_entity_id;
  const current = params?.current_entity_id;
  const successors: unknown = params?.successor_entity_ids;
  const others = Array.isArray(successors)
    ? successors.filter((id): id is string => typeof id === "string" && id !== current) : [];
  let message = typeof requested === "string" ? t("qa.split.requested", { id: requested }) : t("qa.split");
  if (typeof current === "string") message += t("qa.split.current", { id: current });
  if (others.length) message += t("qa.split.verified", { ids: others.join("、") });
  qa.error = { code: error.code, message, hint: t("qa.split.expired") };
}

function composerKey({ question, about, selection }: QaComposer): string {
  return confirmationKey({ question, about, selection });
}


/** 问答的数据来源：核心有全部 qa.* 时用核心；走查构建（--mode qa-mock）用模拟；都没有时为 null，入口不出现。 */
function qaSource(): QaSource | null {
  if (availableAll(QA_COMMANDS) && hasProjectOutput("cli.qa-turn")) {
    return coreSource(call, withProject);
  }
  if (__QA_MOCK__) {
    mock ??= mockSource({ project: () => app.currentId ?? "", sample: mockSample });
    return mock;
  }
  return null;
}

export function qaUsesMock(): boolean {
  return qaSource()?.kind === "mock";
}

export function qaReady(): boolean {
  return app.currentId !== null && qaSource() !== null;
}

/** 走查用：从当前项目取一份已解析资料的第一块，让模拟引用能跳到真实原文。 */
async function mockSample(): Promise<MockSample | null> {
  if (!available("doc.list") || !available("doc.show")) {
    return null;
  }
  const list = await call<DocList>("doc.list", withProject({ limit: 10 }));
  for (const doc of list.data?.documents ?? []) {
    const shown = await call<DocDetail>("doc.show", withProject({ document: doc.document_id, content: true, limit: 5 }));
    const block = shown.data?.content?.blocks.find((entry) => entry.text.trim().length >= 8);
    if (shown.data?.content && block) {
      const text = [...block.text].slice(0, 24).join("");
      return {
        document_id: doc.document_id,
        generation: shown.data.content.generation,
        block_id: block.id,
        block_seq: shown.data.content.blocks.indexOf(block),
        bytes: new TextEncoder().encode(text).length,
        text,
      };
    }
  }
  return null;
}

/** 当前项目变了：丢掉旧项目的一切（含进行中的预览）。 */
function sync(): QaSource | null {
  if (qa.project !== app.currentId) {
    qa.project = app.currentId;
    qa.conversations = [];
    qa.listCursor = undefined;
    qa.listLoaded = false;
    qa.current = null;
    qa.conversation = null;
    qa.turns = [];
    qa.turnsCursor = undefined;
    qa.live = null;
    qa.token = null;
    invalidateCurrentRetry(undefined, "scope");
    qa.error = null;
    qa.gone = {};
    qa.preview = null;
    sourceNames.clear();
  }
  return qaSource();
}

function same(project: string | null): boolean {
  return project !== null && project === app.currentId && project === qa.project;
}

export async function loadConversations(more = false): Promise<void> {
  const source = sync();
  const project = qa.project;
  if (!source) {
    return;
  }
  const outcome = await source.list(more ? qa.listCursor : undefined);
  if (!same(project)) {
    return;
  }
  if (outcome.data) {
    qa.conversations = more ? [...qa.conversations, ...outcome.data.conversations] : outcome.data.conversations;
    qa.listCursor = outcome.data.next_cursor;
  }
  qa.listLoaded = true;
  qa.error = outcome.ok ? null : (outcome.error ?? null);
}

export async function openConversation(id: string | null): Promise<void> {
  const source = sync();
  const project = qa.project;
  if (qa.current !== id) {
    invalidateCurrentRetry(undefined, "scope");
    qa.turns = [];
    qa.turnsCursor = undefined;
    qa.conversation = null;
    if (qa.live && qa.live.conversation_id !== id) {
      qa.live = null;
    }
  }
  qa.current = id;
  if (!source || id === null) {
    return;
  }
  const outcome = await source.show(id);
  if (!same(project) || qa.current !== id) {
    return;
  }
  if (outcome.data) {
    qa.conversation = outcome.data.conversation;
    qa.turns = mergeTurns([], outcome.data.turns);
    qa.turnsCursor = outcome.data.next_cursor;
  }
  qa.error = outcome.ok ? null : (outcome.error ?? null);
}

/** 更早的轮（核心按最近一页给）。 */
export async function loadEarlier(): Promise<void> {
  const source = sync();
  const id = qa.current;
  if (!source || !id || !qa.turnsCursor) {
    return;
  }
  const outcome = await source.show(id, qa.turnsCursor);
  if (outcome.data && qa.current === id) {
    qa.turns = mergeTurns(qa.turns, outcome.data.turns);
    qa.turnsCursor = outcome.data.next_cursor;
  }
}

export async function newConversation(): Promise<void> {
  const source = sync();
  if (!source) {
    return;
  }
  qa.live = null;
  await openConversation(null);
}

function titleOf(question: string): string {
  const line = question.trim().split(/\r?\n/)[0] ?? "";
  const chars = [...line];
  return chars.length > 30 ? `${chars.slice(0, 30).join("")}…` : line;
}

function token(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(12));
  return `qa-${[...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("")}`;
}

export function canRetryCurrent(composer: QaComposer & Partial<Pick<DispatchOptions, "expectedModel">>): boolean {
  const pending = qa.currentRetry;
  return pending !== null && pending.owner === composer.owner &&
    Date.now() < pending.expiresAt &&
    same(pending.project) && pending.conversation === qa.current &&
    pending.key === composerKey(composer) &&
    (!composer.expectedModel || confirmationKey(pending.request.expected_model) === confirmationKey(composer.expectedModel));
}

/** 仅供发送出口使用。入口只给动作与挂载实例，题目和目标从该实例读取。 */
export async function runDisplayedQaRequest(owner: symbol, intent: SendIntent, sendQuestion: SendQuestion): Promise<boolean> {
  const source = sync();
  const project = qa.project;
  if (!source || !project || qa.live || qa.busy || projectArchived()) return false;

  const pending = intent.kind === "confirm" ? qa.currentRetry : null;
  if (intent.kind === "confirm" && pending?.owner !== owner) return false;
  const turn = intent.kind === "regenerate" ? qa.turns.find((entry) => entry.turn_id === intent.turnId) : undefined;
  if (intent.kind === "regenerate" && !turn) return false;
  const inheritedConfigId = turn?.model.config_id ?? pending?.request.inheritedConfigId;
  const display = displays.get(owner);
  const shown = display?.project === project ? display.read(inheritedConfigId) : undefined;
  if (!shown) return false;

  const question = turn?.question ?? shown.question.trim();
  const composer = { ...shown, owner, question };
  if (!question || (pending && !canRetryCurrent(composer))) return false;
  const request: AskRequest = {
    question,
    about: shown.about,
    config: shown.config,
    expected_model: shown.expectedModel,
    retry_of: turn?.turn_id ?? pending?.request.retry_of,
    inheritedConfigId,
    current_confirmation: pending?.credential,
  };
  if (!turn) shown.clearDraft();
  return send(request, composer, source, project, sendQuestion);
}

async function send(
  request: AskRequest, composer: QaComposer & DispatchOptions, source: QaSource, project: string, sendQuestion: SendQuestion,
): Promise<boolean> {
  const { owner } = composer;
  const key = composerKey(composer);
  const revision = ++confirmationRevision;
  const draftAtSend = draftRevision;
  const requestId = Symbol();
  activeRequest = requestId;
  confirmationOwner = owner;
  qa.busy = true;
  qa.error = null;
  qa.restore = null;
  qa.currentRetry = null;
  let conversation = qa.current;
  if (conversation === null) {
    const created = await source.create(titleOf(request.question));
    if (!same(project) || !created.data) {
      qa.error = created.error ?? null;
      if (same(project) && activeRequest === requestId && draftAtSend === draftRevision && !request.retry_of) {
        qa.restore = { owner, question: request.question };
      }
      qa.busy = false;
      return false;
    }
    conversation = created.data.conversation_id;
    qa.current = conversation;
    qa.conversation = created.data;
    qa.conversations = [created.data, ...qa.conversations];
  }
  const live = liveTurn(project, conversation, request.question);
  qa.live = live;
  qa.token = token();
  const routing = {
    ...(request.config ? { config: request.config } : {}),
    ...(request.current_confirmation ? { current: true, current_confirmation: request.current_confirmation } : {}),
    expected_model: request.expected_model,
  };
  const params: QaAskParams = request.retry_of
    ? {
        conversation_id: conversation,
        retry_of: request.retry_of,
        ...routing,
      }
    : {
        conversation_id: conversation,
        question: request.question,
        ...(request.about ? { about: request.about } : {}),
        ...routing,
      };
  const perform = source.kind === "mock" && mock ? mock.ask : sendQuestion;
  const outcome = await perform(
    params,
    (event) => {
      if (qa.live && same(project)) {
        qa.live = applyEvent(qa.live, event);
      }
    },
    qa.token,
  );
  const expiresAt = Date.now() + currentConfirmationLifetimeMs;
  qa.busy = false;
  qa.token = null;
  if (!same(project)) {
    return true;
  }
  const accepted = qa.live?.turn_id ?? null;
  qa.live = null;
  // 完成与停止的回包是整轮；失败、超时、中断时回包是错误加终态摘要（`cli.qa-terminal`），整轮从 qa.show 读。
  if (outcome.ok && isTurn(outcome.data)) {
    qa.turns = mergeTurns(qa.turns, [outcome.data]);
  }
  // 退回未开轮或发送目标已变的题目，允许用户核对后再次发起。
  const targetChanged = outcome.error?.advice?.code === "qa.model_target_changed";
  if (targetChanged && qa.current === conversation && activeRequest === requestId) void composer.refreshTarget();
  const rejected = !outcome.ok && ((outcome.data === undefined && accepted === null) || targetChanged)
    ? (outcome.error ?? null) : null;
  if (qa.current === conversation) {
    await openConversation(conversation);
  }
  await loadConversations();
  // 刷新会清掉错误：被拒的说明放在刷新之后。
  if (same(project) && qa.current === conversation && activeRequest === requestId && rejected) {
    qa.error = rejected;
    if (draftAtSend === draftRevision) qa.restore = { owner, question: request.question };
    const credential = currentConfirmation(rejected);
    if (credential && revision === confirmationRevision) {
      qa.currentRetry = { project, conversation, owner, key, request, credential, expiresAt };
    }
  }
  return true;
}

/** 停止：有轮 ID 时经 qa.cancel 请求；还没拿到轮 ID（核心还没开始这一轮）时中断这次调用。 */
export async function stop(): Promise<void> {
  const source = sync();
  const live = qa.live;
  if (!source || !live) {
    return;
  }
  if (live.turn_id) {
    const outcome = await source.cancel(live.turn_id);
    if (!outcome.ok) {
      qa.error = outcome.error ?? null;
    }
  } else if (qa.token) {
    await cancelCall(qa.token);
  }
}

export async function renameConversation(id: string, title: string): Promise<void> {
  const source = sync();
  if (!source || title.trim() === "") {
    return;
  }
  const outcome = await source.rename(id, title.trim());
  if (outcome.data) {
    const renamed = outcome.data;
    qa.conversations = qa.conversations.map((entry) => (entry.conversation_id === id ? renamed : entry));
    if (qa.current === id) {
      qa.conversation = renamed;
    }
  }
  qa.error = outcome.ok ? null : (outcome.error ?? null);
}

export async function deleteConversation(id: string): Promise<void> {
  const source = sync();
  if (!source) {
    return;
  }
  const outcome = await source.remove(id);
  if (outcome.error?.code === "DENIED") {
    pushNotice(outcome.error.message, { sticky: false });
    return;
  }
  if (!outcome.ok) {
    qa.error = outcome.error ?? null;
    return;
  }
  qa.conversations = qa.conversations.filter((entry) => entry.conversation_id !== id);
  if (qa.current === id) {
    await openConversation(null);
  }
}

/** 引用失效的标记键。 */
export function goneKey(turn: string, citation: string): string {
  return `${turn}|${citation}`;
}

/** 原文定位 → 资料页的路由：块与区间按证据高亮；出处打开检视器；笔记版本带上笔记 ID。 */
export function routeOf(location: SourceLocation, key: string): Route {
  switch (location.type) {
    case "block": {
      const at: DocTarget =
        location.range && location.range.end > location.range.start
          ? { query: "", evidence: { mention: key, generation: location.generation, pieces: [{ block_id: location.block_id, span: location.range }] } }
          : { query: "", generation: location.generation, ...(location.block_seq !== undefined ? { seq: location.block_seq } : {}) };
      return { page: "docs", filters: {}, doc: location.document_id, at };
    }
    case "provenance":
      return { page: "docs", filters: {}, doc: location.document_id };
    case "note":
      return { page: "docs", filters: {}, doc: location.document_id, note: location.note_id };
  }
}

/** 点开引用：经 qa.cite 重新核对（授权、当前可见性、原锚点），可用就到阅读器定位，失效照实说。 */
export async function openCitation(turn: QaTurn, citation: string): Promise<void> {
  const source = sync();
  if (!source) {
    return;
  }
  const outcome = await source.cite(turn.turn_id, citation);
  const found = outcome.data;
  if (!found) {
    qa.error = outcome.error ?? null;
    return;
  }
  if (found.state === "unavailable") {
    qa.gone = { ...qa.gone, [goneKey(turn.turn_id, citation)]: true };
    pushNotice(t("qa.cite.gone"), { sticky: false });
    return;
  }
  if (found.window) {
    // 再点同一条就收起。
    const same = qa.preview?.turn === turn.turn_id && qa.preview.citation === citation;
    qa.preview = same ? null : { turn: turn.turn_id, citation, window: found.window, location: found.location };
    if (!same) {
      // 键值类资料的窗口常常只有一个键或一个值：在原文框上写出是哪份资料（取一次，按文档缓存）。
      const document = found.location.document_id;
      void sourceName(document).then((name) => {
        if (name && qa.preview?.turn === turn.turn_id && qa.preview.citation === citation) {
          qa.preview = { ...qa.preview, source: name };
        }
      });
    }
    return;
  }
  goToSource(found.location, citation);
}

const sourceNames = new Map<string, string>();

/** 引用所在资料的名字：文件名；随手记写“随手记”。取不到时为 null。 */
async function sourceName(document: string): Promise<string | null> {
  const known = sourceNames.get(document);
  if (known !== undefined) {
    return known;
  }
  if (!available("doc.show")) {
    return null;
  }
  const shown = await call<DocDetail>("doc.show", withProject({ document }));
  const doc = shown.data?.document;
  if (!doc) {
    return null;
  }
  const name = doc.first_file_name ?? (doc.first_method === "note" ? t("docs.note.untitled") : null);
  if (name) {
    sourceNames.set(document, name);
  }
  return name;
}

/** 到阅读器里看原文（出处打开检视器）。 */
let sourceStep = 0;

export function goToSource(location: SourceLocation, citation: string): void {
  if (location.type === "provenance") {
    setInspectorOpen(true);
  }
  const route = routeOf(location, citation);
  if (route.page === "docs" && route.at) {
    // 同一条引用再点一次也重新定位、重新钉住（阅读器按目标判断是否已经定位过）。
    sourceStep += 1;
    route.at = { ...route.at, step: sourceStep };
  }
  navigate(route);
}

export function toggleQaPanel(open = !qa.panel): void {
  qa.panel = open;
}

/**
 * 就地入口（gui.md 第 6.18 节）：带着“关于”或题目打开问答。在问答页上就在页里用（页里没有“关于”，只放题目），
 * 别的页面打开右侧的问答面板。`text` 是“关于”标签里先显示的通用说法，面板随后换成对象的名字。
 */
export function askWith(options: { about?: { value: QaAbout; text: string }; question?: string }): void {
  qa.pendingAbout = options.about ?? null;
  qa.pendingQuestion = options.question ?? null;
  if (app.route.page !== "qa") {
    qa.panel = true;
  }
}
