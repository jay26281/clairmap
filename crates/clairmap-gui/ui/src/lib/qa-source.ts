// 问答的数据来源（gui.md 第 6.18 节）：界面只认这个接口，背后是核心的 qa.* 命令或模拟数据。
//
// - 核心：经 `run_command` 调用 qa.*（项目作用域，带当前项目）。`qa.ask` 的流式事件走这次调用专属的 Tauri 通道
//   （ADR-0050 第 2 节，Rust 一侧在 app.rs 与 bridge.rs），只是预览；终态以回包为准。
// - 模拟：只在 `vite build --mode qa-mock` 的走查构建里可用（__QA_MOCK__），正常构建里被摇树去掉；按契约的形状逐段发事件，
//   能停止、能失败、引用有可用与失效两种，用于把界面与测试先做完。
// 能力清单里没有 qa.* 且不是走查构建时没有来源，问答的入口都不出现。

import type { CommandAdvice, Outcome } from "./ipc";
import type {
  QaAskParams,
  QaCancel,
  QaCitation,
  QaConversation,
  QaCounts,
  QaList,
  QaSegment,
  QaShow,
  QaStreamEvent,
  QaTerminal,
  QaTurn,
} from "./qa";

export interface QaSource {
  kind: "core" | "mock";
  list(cursor?: string): Promise<Outcome<QaList>>;
  create(title?: string): Promise<Outcome<QaConversation>>;
  show(conversation: string, cursor?: string): Promise<Outcome<QaShow>>;
  rename(conversation: string, title: string): Promise<Outcome<QaConversation>>;
  /** 核心的 qa.delete 是破坏性命令：确认框在 Rust 一侧。 */
  remove(conversation: string): Promise<Outcome<{ conversation_id: string; deleted: boolean }>>;
  /**
   * 提问或重新生成；流事件经 `onEvent` 送来，终态以回包为准。完成与停止时回包是整轮；
   * 失败、超时、中断时是错误加终态摘要（与核心相同）。
   */
  ask(params: QaAskParams, onEvent: (event: QaStreamEvent) => void, token: string): Promise<Outcome<QaTurn | QaTerminal>>;
  cancel(turn: string): Promise<Outcome<QaCancel>>;
  cite(turn: string, citation: string): Promise<Outcome<QaCitation>>;
}

/** 问答要的核心命令：缺一条就不用核心来源。 */
export const QA_COMMANDS = ["qa.list", "qa.create", "qa.show", "qa.rename", "qa.delete", "qa.ask", "qa.cancel", "qa.cite"] as const;

type Call = <T>(name: (typeof QA_COMMANDS)[number], params: object, token?: string) => Promise<Outcome<T>>;
type StreamCall = <T, E>(name: "qa.ask", params: object, onEvent: (event: E) => void, token?: string) => Promise<Outcome<T>>;

export function coreSource(call: Call, stream: StreamCall, scope: <P extends object>(params: P) => P): QaSource {
  return {
    kind: "core",
    list: (cursor) => call<QaList>("qa.list", scope({ limit: 50, ...(cursor ? { cursor } : {}) })),
    create: (title) => call<QaConversation>("qa.create", scope(title ? { title } : {})),
    show: (conversation_id, cursor) => call<QaShow>("qa.show", scope({ conversation_id, limit: 20, ...(cursor ? { cursor } : {}) })),
    rename: (conversation_id, title) => call<QaConversation>("qa.rename", scope({ conversation_id, title })),
    remove: (conversation_id) => call("qa.delete", scope({ conversation_id })),
    ask: (params, onEvent, token) => stream<QaTurn | QaTerminal, QaStreamEvent>("qa.ask", scope({ ...params }), onEvent, token),
    cancel: (turn_id) => call<QaCancel>("qa.cancel", scope({ turn_id })),
    cite: (turn_id, citation_id) => call<QaCitation>("qa.cite", scope({ turn_id, citation_id })),
  };
}

// —— 模拟 ——

/** 模拟引用指向的一段真实原文（走查时从当前项目取一块，让“点引用回到原文”能真的跳过去）。 */
export interface MockSample {
  document_id: string;
  generation: number;
  block_id: string;
  block_seq: number;
  /** 这块原文开头一段的 UTF-8 字节数（引用的区间）。 */
  bytes: number;
  text: string;
}

export interface MockOptions {
  project: () => string;
  sample?: () => Promise<MockSample | null>;
  /** 两个事件之间等多久（测试里设 0）。 */
  delay?: number;
}

function ok<T>(data: T, advice: CommandAdvice[] = []): Outcome<T> {
  return { ok: true, data, notices: [], suggestions: [], advice };
}

function fail<T>(code: string, message: string): Outcome<T> {
  return { ok: false, error: { code, message }, notices: [], suggestions: [] };
}

const MOCK_MODEL = {
  config_id: "mock",
  config_name: "模拟模型",
  protocol: "openai_compatible",
  model: "mock-7b",
  destination: "local",
  structured: "json_schema",
  template_version: "qa-1",
};

function counts(over: Partial<QaCounts> = {}): QaCounts {
  return { model_attempts: 1, tool_attempts: 0, read_bytes: 0, admitted_bytes: 0, truncated: false, citation_count: 0, ...over };
}

function hlcNow(): { wall_ms: number; counter: number } {
  return { wall_ms: Date.now(), counter: 0 };
}

/** 流事件去掉公共字段（项目、对话、轮 ID、seq）后的部分。 */
type EventBody = QaStreamEvent extends infer E ? (E extends QaStreamEvent ? Omit<E, "project_id" | "conversation_id" | "turn_id" | "seq"> : never) : never;

let mockSeq = 0;
/** 模拟的 UUIDv7 形状：时间在前，字典序即时间序（界面按轮 ID 排序）。 */
function mockId(): string {
  mockSeq += 1;
  const hex = (Date.now() * 1000 + (mockSeq % 1000)).toString(16).padStart(16, "0");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-7${hex.slice(13, 16)}-8000-${String(mockSeq).padStart(12, "0")}`;
}

/**
 * 内存里的模拟来源。题目里带“失败”时这一轮失败（模型失败），带“不足”时答“证据不足”；
 * 其余答三条陈述：第一条引到真实原文（有 `sample` 时），第二条引一个对象，第三条的来源已失效。
 */
export function mockSource(options: MockOptions): QaSource {
  const delay = options.delay ?? 450;
  const conversations = new Map<string, QaConversation>();
  const turns = new Map<string, QaTurn[]>();
  const cancelled = new Set<string>();
  const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

  function touch(id: string): void {
    const found = conversations.get(id);
    if (found) {
      conversations.set(id, { ...found, updated_hlc: hlcNow(), turn_count: turns.get(id)?.length ?? 0 });
    }
  }

  return {
    kind: "mock",
    async list() {
      const all = [...conversations.values()]
        .filter((entry) => entry.project_id === options.project())
        .sort((a, b) => b.updated_hlc.wall_ms - a.updated_hlc.wall_ms);
      return ok({ conversations: all });
    },
    async create(title) {
      const id = mockId();
      const conversation: QaConversation = {
        project_id: options.project(),
        conversation_id: id,
        title: title?.trim() || "新对话",
        created_hlc: hlcNow(),
        updated_hlc: hlcNow(),
        turn_count: 0,
      };
      conversations.set(id, conversation);
      turns.set(id, []);
      return ok(conversation);
    },
    async show(id) {
      const conversation = conversations.get(id);
      if (!conversation || conversation.project_id !== options.project()) {
        return fail("NOT_FOUND", "会话不存在或已删除。");
      }
      return ok({ conversation, turns: [...(turns.get(id) ?? [])].reverse() });
    },
    async rename(id, title) {
      const found = conversations.get(id);
      if (!found) {
        return fail("NOT_FOUND", "会话不存在或已删除。");
      }
      const renamed = { ...found, title: title.trim(), updated_hlc: hlcNow() };
      conversations.set(id, renamed);
      return ok(renamed);
    },
    async remove(id) {
      // 核心的 qa.delete 由 Rust 一侧弹确认框；模拟里直接删。
      if ((turns.get(id) ?? []).some((turn) => turn.status === "running")) {
        return fail("CONFLICT", "这个对话还有进行中的一轮，停止后再删除。");
      }
      const deleted = conversations.delete(id);
      turns.delete(id);
      return ok({ conversation_id: id, deleted });
    },
    async ask(params, onEvent) {
      const conversation = conversations.get(params.conversation_id);
      if (!conversation) {
        return fail("NOT_FOUND", "会话不存在或已删除。");
      }
      const list = turns.get(conversation.conversation_id) ?? [];
      if (list.some((turn) => turn.status === "running")) {
        return fail("CONFLICT", "这个对话已经有一轮在进行。");
      }
      const original = params.retry_of ? list.find((turn) => turn.turn_id === params.retry_of) : undefined;
      const question = original?.question ?? params.question ?? "";
      const project = conversation.project_id;
      const turnId = mockId();
      const base = { project_id: project, conversation_id: conversation.conversation_id, turn_id: turnId };
      const running: QaTurn = {
        ...base,
        ...(params.retry_of ? { retry_of: params.retry_of } : {}),
        question,
        ...(params.about ? { about: params.about } : {}),
        status: "running",
        model: { ...MOCK_MODEL, ...(params.config ? { config_name: params.config } : {}) },
        egress_attempted: false,
        elapsed_ms: 0,
        counts: counts(),
        citations: [],
        queries: [],
      };
      list.push(running);
      turns.set(conversation.conversation_id, list);
      const started = Date.now();
      let seq = 0;
      const emit = (event: EventBody) => {
        seq += 1;
        onEvent({ ...base, seq, ...event } as QaStreamEvent);
      };
      const finish = (turn: QaTurn): Outcome<QaTurn | QaTerminal> => {
        const done = { ...turn, elapsed_ms: Date.now() - started };
        turns.set(
          conversation.conversation_id,
          (turns.get(conversation.conversation_id) ?? []).map((entry) => (entry.turn_id === turnId ? done : entry)),
        );
        touch(conversation.conversation_id);
        const status = done.status === "running" ? "interrupted" : done.status;
        emit({ type: "finished", status, ...(done.reason ? { reason: done.reason } : {}), counts: done.counts });
        if (status === "completed" || status === "cancelled") {
          return ok(done);
        }
        // 与核心相同：失败类终态回包是错误加终态摘要。
        const terminal: QaTerminal = { ...base, status, ...(done.reason ? { reason: done.reason } : {}), counts: done.counts };
        return { ok: false, data: terminal, error: { code: "QA_MODEL_FAILED", message: "本轮未能取得模型回答" }, notices: [], suggestions: [] };
      };
      const stopped = () => cancelled.has(turnId);
      const cancelledTurn = (): Outcome<QaTurn | QaTerminal> => finish({ ...running, status: "cancelled", reason: "cancelled", counts: counts({ tool_attempts: 2 }) });

      emit({ type: "started" });
      emit({ type: "phase", phase: "waiting", counts: counts({ model_attempts: 0 }) });
      await wait(delay);
      if (stopped()) return cancelledTurn();
      emit({ type: "phase", phase: "querying", counts: counts({ tool_attempts: 1 }) });
      await wait(delay);
      if (stopped()) return cancelledTurn();
      if (question.includes("失败")) {
        return finish({ ...running, status: "failed", reason: "model_failed", counts: counts({ tool_attempts: 1 }) });
      }
      const sample = (await options.sample?.()) ?? null;
      emit({ type: "phase", phase: "generating", counts: counts({ tool_attempts: 2, read_bytes: 2048 }) });
      const queries = [
        { tool: "search.project-text", conditions: { query: question.slice(0, 12) }, result_count: sample ? 3 : 0, truncated: false },
        { tool: "entity.list", conditions: { category: "credential", min_documents: 2 }, result_count: 2, truncated: false },
      ];
      if (question.includes("不足")) {
        await wait(delay);
        return finish({
          ...running,
          status: "completed",
          counts: counts({ tool_attempts: 2, read_bytes: 2048 }),
          answer: { kind: "insufficient", label: "insufficient", segments: [], gaps: ["insufficient_evidence", "index_incomplete"] },
          queries,
        });
      }
      const ids = ["c1", "c2", "c3"].map((id) => `${turnId}:${id}`);
      const segments: QaSegment[] = [
        { text: sample ? `资料里提到：${sample.text.slice(0, 40)}` : "当前项目里没有可引用的原文（模拟）。", citation_ids: [ids[0]!] },
        { text: "这个账号的口令在两份资料里出现过。", citation_ids: [ids[1]!, ids[0]!] },
        { text: "另一处记录已被删除，无法再核对。", citation_ids: [ids[2]!] },
      ];
      for (const segment of segments) {
        await wait(delay);
        if (stopped()) return cancelledTurn();
        emit({ type: "segment", segment });
      }
      await wait(delay / 2);
      if (stopped()) return cancelledTurn();
      const citations: QaCitation[] = [
        sample
          ? {
              state: "exact",
              citation_id: ids[0]!,
              source_type: "source_location",
              object_id: sample.document_id,
              // 与核心 #77 起相同：打开时给原文窗口（这里整段就是片段，区间是开头那几个字）。
              window: {
                excerpt: { text: sample.text, start: 0, end: sample.bytes, cut_before: false, cut_after: true },
                ranges: [{ start: 0, end: Math.min(sample.bytes, 6) }],
                range_truncated: false,
              },
              location: {
                type: "block",
                project_id: project,
                document_id: sample.document_id,
                generation: sample.generation,
                block_id: sample.block_id,
                block_seq: sample.block_seq,
                field: "text",
                range: { start: 0, end: sample.bytes },
              },
            }
          : { state: "unavailable", citation_id: ids[0]!, hint: "来源已不可用" },
        sample
          ? {
              state: "exact",
              citation_id: ids[1]!,
              source_type: "document",
              object_id: sample.document_id,
              location: { type: "block", project_id: project, document_id: sample.document_id, generation: sample.generation, block_id: sample.block_id, block_seq: sample.block_seq, field: "text" },
            }
          : { state: "unavailable", citation_id: ids[1]!, hint: "来源已不可用" },
        // 第三条在历史里还算可用，点开复查时才发现已失效（qa.cite 重新核对）。
        { state: "exact", citation_id: ids[2]!, source_type: "document", object_id: "doc_gone", location: { type: "provenance", project_id: project, document_id: "doc_gone", provenance_id: "prv_gone", field: "file_name" } },
      ];
      return finish({
        ...running,
        status: "completed",
        counts: counts({ tool_attempts: 2, read_bytes: 2048, admitted_bytes: 1024, citation_count: 3 }),
        // 与核心相同：只有已知缺口时才给结论标签。
        answer: question.includes("范围")
          ? { kind: "limited", label: "limited", segments, gaps: ["results_truncated"] }
          : { kind: "answered", segments, gaps: [] },
        citations,
        queries,
      });
    },
    async cancel(turn) {
      const running = [...turns.values()].flat().find((entry) => entry.turn_id === turn);
      if (!running || running.status !== "running") {
        return ok({ turn_id: turn, state: "finished" });
      }
      const already = cancelled.has(turn);
      cancelled.add(turn);
      return ok({ turn_id: turn, state: already ? "already_requested" : "requested" });
    },
    async cite(turn, citation) {
      const found = [...turns.values()].flat().find((entry) => entry.turn_id === turn);
      const hit = found?.citations.find((entry) => entry.citation_id === citation);
      if (!hit) {
        return fail("NOT_FOUND", "没有这条引用。");
      }
      if (hit.state === "exact" && hit.object_id === "doc_gone") {
        return ok({ state: "unavailable", citation_id: citation, hint: "来源已不可用" });
      }
      return ok(hit);
    },
  };
}
