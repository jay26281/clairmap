// 项目问答（gui.md 第 6.18 节，ADR-0050）：契约的前端类型与纯函数。
// 流式预览按 `QaStreamEvent` 逐条累积（只认当前项目、当前对话、本轮、严格递增的 seq）；
// 整轮提交后以发送调用的终态回包或 `qa.show` 为准，预览只是预览（QA4：提交后才能复制）。
// 问题、回答、对话标题、查询条件都来自用户、资料或模型，显示一律经 SafeText。

import type { Hlc, LocateWindow } from "./commands";

export interface QaConversation {
  project_id: string;
  conversation_id: string;
  title: string;
  created_hlc: Hlc;
  updated_hlc: Hlc;
  turn_count: number;
}

export interface QaList {
  conversations: QaConversation[];
  next_cursor?: string;
}

export interface QaSegment {
  text: string;
  citation_ids: string[];
}

export type QaAnswerKind = "answered" | "insufficient" | "limited";
/** 只有已知具体缺口时核心才给的标签（#79 起）；没有就不显示任何结论标签。 */
export type QaAnswerLabel = "insufficient" | "limited";
/** 范围缺口的代码（command-api.md 第 17 节）：每个都要有中文说明（`qa.gap.<代码>`），测试核对。 */
export const QA_GAPS = [
  "insufficient_evidence",
  "index_incomplete",
  "results_truncated",
  "context_truncated",
  "budget_exceeded",
  "projection_incomplete",
  "source_unparsed",
  "query_incomplete",
  "tool_unavailable",
  "source_unavailable",
] as const;
export type QaGap = (typeof QA_GAPS)[number];
export type QaTurnStatus = "running" | "completed" | "cancelled" | "timed_out" | "failed" | "interrupted";
export type QaTerminalStatus = Exclude<QaTurnStatus, "running">;
export type QaReason =
  | "cancelled"
  | "interrupted"
  | "timeout"
  | "budget_exceeded"
  | "source_changed"
  | "configuration_changed"
  | "template_unavailable"
  | "gate_online"
  | "model_unavailable"
  | "model_failed"
  | "invalid_output";
export type QaPhase = "waiting" | "querying" | "generating";

export interface QaCounts {
  model_attempts: number;
  tool_attempts: number;
  read_bytes: number;
  admitted_bytes: number;
  truncated: boolean;
  citation_count: number;
}

/** 原文定位（ADR-0048）：块、出处或笔记版本里的 UTF-8 字节区间。 */
export type SourceLocation =
  | {
      type: "block";
      project_id: string;
      document_id: string;
      /** 资料修订（选区问答的锚点照 doc locate 的结果原样带回）。 */
      doc_epoch?: { hlc: { wall_ms: number; counter: number }; client_id: string };
      generation: number;
      block_id: string;
      block_seq?: number;
      field: string;
      range?: { start: number; end: number };
    }
  | { type: "provenance"; project_id: string; document_id: string; provenance_id: string; field: string }
  | { type: "note"; project_id: string; document_id: string; note_id: string; version_id: string; field: string };

export type QaSourceKind = "document" | "mention" | "entity" | "relation" | "source_location";

export type QaCitation =
  | {
      state: "exact";
      citation_id: string;
      source_type: QaSourceKind;
      object_id: string;
      location: SourceLocation;
      /** `qa.cite` 打开时在活快照取得的原文窗口（核心 #77 起）；有它就先在对话里显示原文，不必跳走。 */
      window?: LocateWindow;
    }
  | { state: "unavailable"; citation_id: string; hint: string };

export type QaAbout =
  | { type: "document" | "mention" | "entity" | "relation"; id: string }
  | { type: "source_location"; location: SourceLocation }
  /** 同一份资料里的几个块（如表格同一行的几格），至多 24 个、合计 1024 字节（核心 #120）。 */
  | { type: "source_locations"; locations: SourceLocation[] };

export interface QaQuerySummary {
  tool: string;
  conditions: Record<string, unknown>;
  result_count: number;
  truncated: boolean;
}

export interface QaModel {
  config_id: string;
  config_name: string;
  protocol: string;
  model: string;
  destination: string;
  structured: string;
  template_version: string;
}

export interface QaTurn {
  project_id: string;
  conversation_id: string;
  turn_id: string;
  retry_of?: string;
  question: string;
  about?: QaAbout;
  status: QaTurnStatus;
  model: QaModel;
  egress_attempted: boolean;
  reason?: QaReason;
  elapsed_ms: number;
  counts: QaCounts;
  answer?: { kind: QaAnswerKind; label?: QaAnswerLabel; segments: QaSegment[]; gaps: QaGap[] };
  citations: QaCitation[];
  queries: QaQuerySummary[];
}

/** 失败、超时、中断时 发送调用的回包：错误加这一轮的终态摘要（`cli.qa-terminal`），整轮从 `qa.show` 读。 */
export interface QaTerminal {
  project_id: string;
  conversation_id: string;
  turn_id: string;
  status: QaTerminalStatus;
  reason?: QaReason;
  counts: QaCounts;
}

/** 回包是不是整轮（终态摘要没有题目与模型）。 */
export function isTurn(data: QaTurn | QaTerminal | undefined): data is QaTurn {
  return data !== undefined && "question" in data && "model" in data;
}

export interface QaShow {
  conversation: QaConversation;
  /** 核心按时间倒序给最近一页；界面按正序显示。 */
  turns: QaTurn[];
  next_cursor?: string;
}

export interface QaCancel {
  turn_id: string;
  state: "requested" | "already_requested" | "finished";
}

export interface QaReading {
  percent?: number;
}

interface StreamBase {
  project_id: string;
  conversation_id: string;
  turn_id: string;
  seq: number;
}

export type QaStreamEvent =
  | (StreamBase & { type: "started" })
  | (StreamBase & { type: "phase"; phase: QaPhase; counts: QaCounts; reading?: QaReading })
  | (StreamBase & { type: "segment"; segment: QaSegment })
  | (StreamBase & { type: "finished"; status: QaTerminalStatus; reason?: QaReason; counts: QaCounts });

export interface QaModelTarget {
  config_id: string;
  base_url: string;
  use_default: boolean;
}

export interface QaAskParams {
  expected_model: QaModelTarget;
  conversation_id: string;
  config?: string;
  question?: string;
  retry_of?: string;
  current?: boolean;
  current_confirmation?: string;
  about?: QaAbout;
}

// —— 流式预览 ——

/** 正在进行的一轮：题目在本地，其余全来自流事件。 */
export interface LiveTurn {
  project_id: string;
  conversation_id: string;
  question: string;
  turn_id: string | null;
  seq: number;
  /** 发问的时刻（毫秒）：已等的秒数从这里算，页面切走再回来不从头数。 */
  started_at: number;
  phase: QaPhase | null;
  /** 模型服务还在读提示时有值。 */
  reading: QaReading | null;
  counts: QaCounts | null;
  segments: QaSegment[];
  finished: { status: QaTerminalStatus; reason?: QaReason } | null;
}

export function liveTurn(project: string, conversation: string, question: string): LiveTurn {
  return { project_id: project, conversation_id: conversation, question, turn_id: null, seq: 0, started_at: Date.now(), phase: null, reading: null, counts: null, segments: [], finished: null };
}

/**
 * 把一条流事件并进预览；返回新的预览，不认的事件原样返回。
 * 丢弃：别的项目或对话的（切换项目后旧流的残余）、别的轮的（`started` 定下轮 ID）、seq 不比已收的大的（重复或乱序）、终态之后的。
 */
export function applyEvent(live: LiveTurn, event: QaStreamEvent): LiveTurn {
  if (event.project_id !== live.project_id || event.conversation_id !== live.conversation_id || live.finished) {
    return live;
  }
  if (live.turn_id !== null && event.turn_id !== live.turn_id) {
    return live;
  }
  if (event.seq <= live.seq) {
    return live;
  }
  const next: LiveTurn = { ...live, turn_id: event.turn_id, seq: event.seq };
  switch (event.type) {
    case "started":
      return next;
    case "phase":
      return { ...next, phase: event.phase, reading: event.reading ?? null, counts: event.counts };
    case "segment":
      return { ...next, segments: [...live.segments, event.segment] };
    case "finished":
      return { ...next, counts: event.counts, finished: { status: event.status, reason: event.reason } };
  }
}

// —— 引用与复制 ——

/** 引用编号：按在陈述里第一次出现的顺序从 1 编起（同一轮内）。 */
export function citationNumbers(segments: readonly QaSegment[]): Map<string, number> {
  const numbers = new Map<string, number>();
  for (const segment of segments) {
    for (const id of segment.citation_ids) {
      if (!numbers.has(id)) {
        numbers.set(id, numbers.size + 1);
      }
    }
  }
  return numbers;
}

/** 复制用的纯文本：每条陈述一段，后面带引用编号；末尾注明是模型生成。只在整轮提交后可用（QA4）。 */
export function answerText(turn: QaTurn, generatedNote: string): string {
  const segments = turn.answer?.segments ?? [];
  const numbers = citationNumbers(segments);
  const body = segments.map((segment) => segment.text + segment.citation_ids.map((id) => `[${numbers.get(id)}]`).join(""));
  return [...body, "", generatedNote].join("\n");
}

/** 能不能复制：只有已提交且成功完成的轮。 */
export function canCopy(turn: QaTurn | null | undefined): boolean {
  return turn?.status === "completed" && (turn.answer?.segments.length ?? 0) > 0;
}

/** 查询摘要的条件写成一行：键=值，值是字符串时原样，其余按 JSON。 */
export function conditionsText(conditions: Record<string, unknown>): string {
  return Object.keys(conditions)
    .sort()
    .map((key) => {
      const value = conditions[key];
      return `${key}=${typeof value === "string" ? value : JSON.stringify(value)}`;
    })
    .join("，");
}

/** `qa.show` 给的是最近一页、新到旧：并到已有的历史里，按轮 ID 去重，正序排列（轮 ID 是 UUIDv7，按字典序即时间序）。 */
export function mergeTurns(existing: readonly QaTurn[], page: readonly QaTurn[]): QaTurn[] {
  const byId = new Map(existing.map((turn) => [turn.turn_id, turn]));
  for (const turn of page) {
    byId.set(turn.turn_id, turn);
  }
  return [...byId.values()].sort((a, b) => (a.turn_id < b.turn_id ? -1 : a.turn_id > b.turn_id ? 1 : 0));
}

/** 查询工具的中文名：工具名由规范名派生（`search.project-text` → `search_project-text`），认不出的照原样显示。 */
const TOOL_NAMES: Record<string, string> = {
  search_project_text: "检索项目资料",
  search_text: "检索资料",
  entity_list: "列出实体",
  entity_show: "查看实体",
  entity_stats: "实体统计",
  relation_list: "列出关系",
  relation_show: "查看关系",
  graph_neighbors: "查看图谱邻居",
  graph_summary: "图谱概况",
  doc_list: "列出资料",
  doc_show: "读资料正文",
  doc_locate: "定位原文",
  doc_provenance: "查看出处",
  note_show: "查看笔记",
};

export function toolName(tool: string): string {
  return TOOL_NAMES[tool.replace(/[.-]/g, "_")] ?? tool;
}

/**
 * 答案的结论标签与原因（#79 起）：只看核心给的 `label`，没有就什么都不显示（不再有“完整”之类的结论）；
 * 有标签时用 `gaps` 写出原因。答“证据不足”时上面已有整句说明，原因里不再重复“证据不足”。
 */
export function answerLabel(answer: { kind: QaAnswerKind; label?: QaAnswerLabel; gaps: QaGap[] }): { label: QaAnswerLabel; gaps: QaGap[] } | null {
  if (!answer.label) {
    return null;
  }
  const gaps = answer.kind === "insufficient" ? answer.gaps.filter((gap) => gap !== "insufficient_evidence") : answer.gaps;
  return { label: answer.label, gaps };
}

/** “关于”标签里的名字：去掉换行与多余空白，超过 `max` 个字符时截断加省略号（按 Unicode 字符计）。 */
export function shortName(text: string, max = 24): string {
  const chars = [...text.replace(/\s+/g, " ").trim()];
  return chars.length > max ? `${chars.slice(0, max).join("")}…` : chars.join("");
}
