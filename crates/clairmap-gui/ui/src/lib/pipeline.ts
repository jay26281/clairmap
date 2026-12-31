// 后台流水线（gui.md 第 6.16 节，ADR-0052 D174–D176，command-api.md 第 18 节）：契约的形状、界面要的换算，以及数据来源。
//
// - 核心：经 `run_command` 调用 pipeline.*（项目作用域）。核心开放这几条命令之后，在 `COMMANDS` 里登记它们并换成 `coreSource`。
// - 模拟：只在 `vite build --mode pipeline-mock` 的走查构建里可用（__PIPELINE_MOCK__），正常构建里被摇树去掉；
//   按契约的形状给出逐步推进的进度、几种等待条件与失败项，用于先把面板、顶栏、检索与实体页的提示做完。
// 两者都没有时没有来源：面板退回原来的写法（本窗口任务与最近批次），加一句“待核心更新”。

import { t, type MessageKey } from "./i18n";
import type { Outcome } from "./ipc";

export type PipelineSegment = "parse" | "extract" | "graph" | "index" | "llm";
export const SEGMENTS: readonly PipelineSegment[] = ["parse", "extract", "graph", "index", "llm"];

export type SegmentUnit = "document" | "index_target" | "llm_job";
export type SegmentState = "running" | "waiting_lock" | "waiting" | "queued" | "idle" | "disabled";
export type WaitCondition =
  | "awaiting_password"
  | "held"
  | "sandbox_unavailable"
  | "llm_disabled"
  | "llm_unavailable"
  | "llm_paused"
  | "llm_stopped"
  | "llm_untested"
  | "backfill_required"
  | "rules_changed"
  | "registered_entities"
  | "registered_ocr_disabled"
  | "registered_ocr_unavailable"
  | "upstream_publication";

export interface ReasonCount {
  reason: string;
  count: number;
}

export interface WaitCount {
  condition: WaitCondition;
  count: number;
}

export interface SegmentStatus {
  segment: PipelineSegment;
  unit: SegmentUnit;
  state: SegmentState;
  total: number;
  done: number;
  /** 模型段：`done` 里只判好一部分的资料数。 */
  partial?: number;
  /** 模型段：因模型服务用不了停过，歇够了，可以再推进（核心会先测连通）。 */
  resumable?: boolean;
  running: number;
  pending: number;
  failed: number;
  failed_by_reason?: ReasonCount[];
  waiting?: WaitCount[];
  rate_per_min?: number;
  eta_secs?: number;
  summary_pending?: boolean;
}

interface ReadingUpdate {
  checking: boolean;
  counts?: {
    eligible: number;
    with_registered: { documents: number };
    queued: number;
    running: number;
    excluded: number;
    failed: number;
    model_followup: number;
  };
}

export interface PipelineStatus {
  caught_up: boolean;
  segments: SegmentStatus[];
  /** 在排队或正在解析、抽取、整理图谱、算风险的资料数，与发现覆盖里的同一个数；没有时不报。 */
  unfinished?: number;
  /** 删掉的资料还在清理。 */
  cleaning?: boolean;
  /** 规则或模型词表变过、或没用上词表，重抽可以改善；没有这种资料时不报。 */
  reextract?: ReextractHint;
  reparse_changed?: ReadingUpdate;
  /** 图谱放不下新结果、连累风险停住的资料；没有时不报。 */
  unpublished?: UnpublishedHint;
  /** 图片没有识别文字的资料；没有时不报。 */
  ocr_skipped?: OcrSkippedHint;
  /** 有的部分没读出来、照常算了风险的资料；没有时不报。 */
  partly_read?: PartlyReadHint;
  /** 没读成的资料与还不支持的格式；都没有时不报。 */
  not_read?: NotReadHint;
}

export interface NotReadHint {
  /** 本来该读、没读成的，是下面四种之和。 */
  total: number;
  parse_failed?: number;
  awaiting_password?: number;
  held?: number;
  /** 加密或分卷，读不了的。 */
  unreadable?: number;
  /** 上一项里正文加密、只读到了宏代码的。 */
  macros_only?: number;
  unsupported?: number;
  /** 项目里一份都没读成。 */
  nothing_read?: boolean;
  /** 是哪几份，至多 20 份。文件名是资料里的文字，只经 SafeText 显示。 */
  documents?: { document_id: string; file_name?: string; kind: string }[];
  /** 还有几份没有列出。 */
  unlisted?: number;
  /** 看全部的完整命令。 */
  command: string;
}

/** 没读到内容的一份停在哪一步；不认识的按“还不支持”说，不漏掉。 */
export function notReadKind(kind: string): string {
  switch (kind) {
    case "parse_failed":
      return t("not_read.kind.parse_failed");
    case "awaiting_password":
      return t("not_read.kind.awaiting_password");
    case "held":
      return t("not_read.kind.held");
    case "unreadable":
      return t("not_read.kind.unreadable");
    default:
      return t("not_read.kind.unsupported");
  }
}

/** 本来该读、没读成的一句话；没有时为空。 */
export function notReadText(hint: NotReadHint | undefined): string {
  if (!hint || hint.total === 0) {
    return "";
  }
  const kinds = [
    ["not_read.parse_failed", hint.parse_failed],
    ["not_read.awaiting_password", hint.awaiting_password],
    ["not_read.held", hint.held],
    ["not_read.unreadable", hint.unreadable],
  ] as const;
  const parts = kinds.filter(([, count]) => (count ?? 0) > 0).map(([key, count]) => t(key, { count: (count ?? 0).toLocaleString() }));
  const macros = (hint.macros_only ?? 0) > 0 ? t("not_read.macros_only", { count: (hint.macros_only ?? 0).toLocaleString() }) : "";
  const text = `${t("not_read.text", { count: hint.total.toLocaleString(), kinds: parts.join("、") })}${macros}`;
  return (hint.unreadable ?? 0) > 0 ? `${text}${t("not_read.unreadable.how")}` : text;
}

/** 还不支持的格式，写得淡一点，不进提示框；没有时为空。 */
export function unsupportedText(hint: NotReadHint | undefined): string {
  return (hint?.unsupported ?? 0) > 0 ? t("not_read.unsupported", { count: (hint?.unsupported ?? 0).toLocaleString() }) : "";
}

/** 有资料没读全或没算风险：没有发现时不能就写“没有发现”。 */
export function resultsIncomplete(hints: { unpublished?: UnpublishedHint; ocr_skipped?: OcrSkippedHint; partly_read?: PartlyReadHint; not_read?: NotReadHint } | null | undefined): boolean {
  return !!hints && !!(hints.unpublished || hints.ocr_skipped || hints.partly_read || (hints.not_read && (hints.not_read.total > 0 || hints.not_read.nothing_read)));
}

/** 有的部分没读出来的资料。文件名只经 SafeText 显示。 */
export interface PartlyReadHint {
  total: number;
  documents: { document_id: string; file_name?: string }[];
}

/** 图片没有识别文字的资料。文件名是资料里的文字，只经 SafeText 显示。 */
export interface OcrSkippedHint {
  total: number;
  documents: { document_id: string; file_name?: string }[];
  /** 其中上次补做没有成功、要先重试的。没有时不带。 */
  failed?: number;
  /** 补做识别的完整命令；归档的项目不给。 */
  command?: string;
  retry_command?: string;
}

export interface ReextractHint {
  rules_changed: number;
  missing_model_terms: number;
  /** 变过的词典与规则：ID 是用户自己起的，只经 SafeText 显示；模型词表另有中文名。 */
  changed?: { id: string; name?: string }[];
  waiting_risk: number;
  /** 模型词表读不出来，现在重抽一定失败。 */
  dictionary_unreadable?: boolean;
  /** 按旧规则抽过、已经排队或正在重抽的资料数。 */
  reextracting?: number;
  /** 有旧版的模型判断、现在又没有可用的模型：有几份可能先别重抽。 */
  judgements_at_risk?: boolean;
}

/** 提示里最多列出的名称数，多的只写总数；与命令行一致。 */
const MAX_REEXTRACT_NAMES = 3;

/** 重抽提示的一句话（gui.md 第 6.16 节），各部分只在份数不为 0 时写；没有可写的为空。 */
export function reextractText(hint: ReextractHint | undefined): string {
  if (!hint) {
    return "";
  }
  const count = (value: number): string => value.toLocaleString();
  const parts: string[] = [];
  if (hint.rules_changed > 0) {
    const changed = hint.changed ?? [];
    const listed = changed.slice(0, MAX_REEXTRACT_NAMES).map((source) => source.name ?? source.id).join("、");
    const names = changed.length > MAX_REEXTRACT_NAMES ? t("reextract.more", { names: listed, count: changed.length }) : listed;
    parts.push(t("reextract.changed", { names: names === "" ? t("reextract.rules") : names, count: count(hint.rules_changed) }));
    if (hint.waiting_risk > 0) {
      parts.push(t("reextract.waiting", { count: count(hint.waiting_risk) }));
    }
  }
  if (hint.dictionary_unreadable) {
    parts.push(t("reextract.unreadable"));
  } else if (hint.missing_model_terms > 0) {
    parts.push(t("reextract.missing", { count: count(hint.missing_model_terms) }));
  }
  if (hint.judgements_at_risk && !hint.dictionary_unreadable) {
    parts.push(t("reextract.hold"));
  }
  return parts.join("");
}

/** 太大的表怎么拆；还没读完时只有 `cells`。 */
export interface SplitTable {
  cells: number;
  columns?: number;
  rows?: number;
  /** 还没抽取完，到时可能要再少一些；算准了的不带。 */
  estimated?: boolean;
}

/** 拆表的一句话；没有办法的为空。 */
export function splitText(split: SplitTable | null | undefined): string {
  if (!split) {
    return "";
  }
  const text = split.columns !== undefined && split.rows !== undefined
    ? t("split.rows", { columns: split.columns.toLocaleString(), rows: split.rows.toLocaleString() })
    : t("split.cells", { cells: split.cells.toLocaleString() });
  return split.estimated ? `${text}${t("split.estimated")}` : text;
}

export interface UnpublishedHint {
  total: number;
  /** 其中用户指定按表格读、图谱放不下的，改回文本就能恢复。 */
  tables: number;
  /** 其中从没发布过、没有算风险的；其余的风险停在上一次。没有时不带。 */
  not_analyzed?: number;
  /** 上面的份数按原因分，加起来相等。 */
  not_analyzed_by_cause?: { cause: string; count: number }[];
  /** 其中正在重新处理的；没有时不带。 */
  reprocessing?: number;
  /** 风险也跟着停住的别的资料数。 */
  waiting_risk: number;
  /** 文件名是资料里的文字，只经 SafeText 显示。 */
  documents: { document_id: string; file_name?: string; reason: string; not_analyzed?: string; reprocessing?: boolean; command?: string }[];
}

/** 上面这种资料的一句话（gui.md 第 6.16 节），各部分只在份数不为 0 时写；没有可写的为空。 */
export function unpublishedText(hint: UnpublishedHint | undefined): string {
  if (!hint) {
    return "";
  }
  const count = (value: number): string => value.toLocaleString();
  const never = hint.not_analyzed ?? 0;
  const reprocessing = hint.reprocessing ?? 0;
  const kept = hint.total - never - reprocessing;
  const parts: string[] = [];
  if (never > 0) {
    const causes = (hint.not_analyzed_by_cause ?? []).map((item) => t("unpublished.cause.count", { count: count(item.count), cause: notAnalyzedCause(item.cause) }));
    parts.push(causes.length > 0 ? t("unpublished.never.causes", { count: count(never), causes: causes.join("；") }) : t("unpublished.never", { count: count(never) }));
  }
  if (kept > 0) {
    parts.push(t("unpublished.rest", { count: count(kept) }));
  }
  if (hint.tables > 0) {
    parts.push(t("unpublished.tables", { count: count(hint.tables) }));
  }
  if (reprocessing > 0) {
    parts.push(t("unpublished.reprocessing", { count: count(reprocessing) }));
  }
  if (hint.waiting_risk > 0) {
    parts.push(t("unpublished.waiting", { count: count(hint.waiting_risk) }));
  }
  return parts.join("");
}

/** 没有算风险的原因，接在份数或文件名后面；不认识的按“别的原因”说，不漏掉。 */
export function notAnalyzedCause(cause: string): string {
  switch (cause) {
    case "partial_parse":
      return t("unpublished.cause.partial_parse");
    case "truncated_extraction":
      return t("unpublished.cause.truncated_extraction");
    case "extract_failed":
      return t("unpublished.cause.extract_failed");
    case "value_too_frequent":
      return t("unpublished.cause.value_too_frequent");
    case "too_large":
      return t("unpublished.cause.too_large");
    default:
      return t("unpublished.cause.other");
  }
}

/** 没读全、没算风险的一句话说明，几种分开；都没有时为空。 */
export function unreadText(hints: { unpublished?: UnpublishedHint; ocr_skipped?: OcrSkippedHint; partly_read?: PartlyReadHint; not_read?: NotReadHint }): string {
  return `${notReadText(hints.not_read)}${unpublishedText(hints.unpublished)}${ocrSkippedText(hints.ocr_skipped)}${partlyReadText(hints.partly_read)}`;
}

/** 有的部分没读出来的一句话；没有时为空。 */
export function partlyReadText(hint: PartlyReadHint | undefined): string {
  return hint ? t("partly_read.text", { count: hint.total.toLocaleString() }) : "";
}

/** 图片没识别的一句话；没有时为空。 */
export function ocrSkippedText(hint: OcrSkippedHint | undefined): string {
  return hint ? t("ocr_skipped.text", { count: hint.total.toLocaleString() }) : "";
}

/**
 * 后台流水线会不会自己接着做风险分析（BUG-11）：只看核心报来的 `pipeline.status` 里有没有风险段（`risk`），
 * 有、没关掉、也不在等条件（授权、规则更新这类要用户点的）时才算会。核心还没把风险段接进流水线时不报这一段，一律算不会；
 * 状态还没取到时也算不会。界面只在算会的时候写“后台会接着做”。
 * 例外：`rules_changed` 的计数为 0 时没有要用户点的，剩下的都在待办里，后台会做完。
 *
 * `anyPaused`：用户暂停了任意一段时，后台调用的 `segment` 列表来自 `SEGMENTS`，里面没有风险段，等于风险段也跟着停了，
 * 这时算不会（R1-1 验收第 3 条）。不把风险段带进 `segment` 列表：PR 144 合并之前核心不认这个值。
 */
export function backgroundDoesRisk(status: PipelineStatus | null, anyPaused = false): boolean {
  if (anyPaused) {
    return false;
  }
  // 风险段的名字不在 PipelineSegment 里：面板还不画这一段，这里只认核心报来的名字。
  const segment = status?.segments.find((item) => isRisk(item));
  if (!segment) {
    return false;
  }
  return segment.state !== "disabled" && segment.state !== "waiting" && (segment.waiting ?? []).every((wait) => wait.condition === "rules_changed" && wait.count === 0);
}

/**
 * 抽取、图谱、风险这一串还在往下做时还剩多少份，停着时为 null。只算不用用户动手、自己会做完的：
 * 暂停的、只剩等待条件的（等同意、等口令、沙箱用不了）不算，那时要照常给用户下一步。
 * 只剩账号、口令这类跨资料的，或正在做收尾时，份数为 0。说在做的，后台循环必须真会去做（`hasWork`）。
 *
 * `resting`：后台白跑了一轮，正隔一会儿再试，排着的不算在做；`ownRun` 为真时，“进行中”是本窗口又在试，也不算。
 */
export function chainLeft(
  status: PipelineStatus | null,
  paused: (segment: PipelineSegment) => boolean,
  anyPaused: boolean,
  { resting = false, ownRun = false }: { resting?: boolean; ownRun?: boolean } = {},
): number | null {
  let moving = false;
  let left = 0;
  for (const segment of status?.segments ?? []) {
    const risk = isRisk(segment);
    if (!risk && segment.segment !== "extract" && segment.segment !== "graph") {
      continue;
    }
    if (segment.state === "disabled" || segment.state === "waiting") {
      continue;
    }
    // 别的程序正在做的，本窗口暂停也拦不住它；风险段跟着任何一段的暂停停下。
    const busy = segment.state === "running" || segment.state === "waiting_lock";
    if (busy ? resting && ownRun : resting || (risk ? anyPaused : paused(segment.segment))) {
      continue;
    }
    const count = remainingOf(segment);
    // 图谱的收尾（跨文件核对、规则证明）做完，可能又有资料可以算风险
    const upkeep = segment.segment === "graph" && segment.summary_pending === true;
    if (busy || count > 0 || upkeep || (risk && segment.state === "queued")) {
      moving = true;
      left += count;
    }
  }
  return moving ? left : null;
}

/**
 * 还没处理完的资料数，核心在状态里直接给，与覆盖里的是同一个数。状态还没取到时为 null。
 * 覆盖不跟着每一批重读，页面上的份数用这个，跟着后台往下减。
 */
export function unfinishedLeft(status: PipelineStatus | null): number | null {
  return status ? (status.unfinished ?? 0) : null;
}

/** 沙箱用不了、解析不了的资料数：等多久都不会自己做完。 */
export function sandboxBlocked(status: PipelineStatus | null): number {
  return (segmentOf(status, "parse")?.waiting ?? []).filter((wait) => wait.condition === "sandbox_unavailable").reduce((sum, wait) => sum + wait.count, 0);
}

/**
 * 风险结果可能变了没有：发现页与概览据此重读，不用离开再回来。还有没有资料等重抽、整条追平没有、风险段在不在做、
 * 停下时做到哪，有一样变了就算。后台正做着的时候只看在不在做、还有没有按旧规则没排进来的，不跟着每一批重读。状态还没取到时为 null。
 * `runs` 是后台做过几次风险（`pipeline.riskRuns`）：在两次刷新之间就做完、份数又没变的，靠它看出来。
 */
export function riskProgress(status: PipelineStatus | null, runs = 0): string | null {
  if (!status) {
    return null;
  }
  const risk = status.segments.find((segment) => isRisk(segment));
  const working = risk?.state === "queued" || risk?.state === "running";
  const settled = risk && !working ? [runs, risk.state, risk.done, risk.failed, ...(risk.waiting ?? []).map((wait) => `${wait.condition}:${wait.count}`)] : [];
  const unplanned = (risk?.waiting ?? []).some((wait) => wait.condition === "rules_changed" && wait.count > 0);
  return [status.reextract?.rules_changed ?? 0, Boolean(status.reextract?.reextracting), status.caught_up, Boolean(status.unfinished), Boolean(status.cleaning), working, unplanned, ...settled].join("/");
}

export interface SegmentRun {
  segment: PipelineSegment;
  processed: number;
  failed: number;
  remaining: number;
  state: SegmentState;
  op_id?: string;
  waiting?: WaitCount[];
  /** 剩下的待办再跑一次也做不了的原因。 */
  blocked?: string;
}

export interface PipelineRun {
  segments: SegmentRun[];
  caught_up: boolean;
  reparse_changed?: ReadingUpdate;
  budget_reached?: boolean;
  yielded?: boolean;
  interrupted?: boolean;
}

export interface PipelineFailure {
  document_id: string;
  /** 首次出处的文件名：资料里的文字，不可信，只经 SafeText 显示。随手记没有。 */
  file_name?: string;
  reason: string;
  /** 核心按原因代码取自固定文案表的说明。 */
  reason_text: string;
  last_attempt_at: string;
  attempts: number;
  retryable: boolean;
  /** 重试没有用时真能做的事，核心给的固定文字与命令。 */
  next_step?: string;
  job_id?: string;
  channel?: string;
}

export interface PipelineFailures {
  segment: PipelineSegment;
  items: PipelineFailure[];
  next_cursor?: string;
}

export interface PipelineRetryResult {
  segment: PipelineSegment;
  requeued: number;
}

export interface PipelineRunParams {
  budget_secs?: number;
  segment?: PipelineSegment[];
}

export interface PipelineFailuresParams {
  segment: PipelineSegment;
  reason?: string[];
  limit?: number;
  cursor?: string;
}

/** `reason`、`doc`、`all` 恰好给一种。 */
export type PipelineRetryParams = { segment: PipelineSegment } & ({ reason: string[] } | { doc: string[] } | { all: true });

// —— 换算 ——

/** 顶栏与面板顶上的总进度：不算不适用的段。各段单位不同（资料、索引目标、模型任务），这里只是“还剩多少事”的直观量。 */
export interface Overall {
  done: number;
  total: number;
  failed: number;
  /** 还有可做的待办（等待条件与失败不算）。核心没报追平，而其实什么都没在做、只等用户同意的，也不算。 */
  active: boolean;
  awaitingPassword?: number;
  reading?: { checking: boolean; registered: number };
  /** 等用户同意才开始的资料数（规则变更待重抽、升级后待回填）：核心把它们算作已追平，界面单独提示。 */
  consent: number;
  /** 除了等同意，还有别的在等用户处理（口令、沙箱、模型停住、有资料的风险没有更新这些）：写等同意时一并说到。没有时不带。 */
  others?: true;
  /** 上面有人工登记、还没补做文字识别的资料数，而识别现在做不了：眼下没有要同意的，但也不能写“已全部处理完”。没有时不带。 */
  unread?: number;
  /** 风险规则变了、旧结果还没重算：面板不画风险段，只用来不写“已全部处理完”。没有这种情况时不给。 */
  riskRules?: true;
  /**
   * 计数都已追平、只在做收尾整理的段（导航摘要或图谱总览统计补齐中的 `summary_pending`，检索索引补建时的扫描）：
   * 这时不写“处理中 N / N”，按段写在做什么。有段还有待办时为空。
   */
  upkeep: PipelineSegment[];
  /** 前几段都没有要做的了，正在算风险：核心风险段的已完成与总数，写在顶上。没在算时不带。 */
  risk?: { done: number; total: number };
  /** 没有活可做了，但有资料图谱放不下、风险停住（`unpublished`）：既不是处理中，也不是已全部处理完。没有时不带。 */
  held?: boolean;
  /** 活都做完了，但有图片没识别，或有的部分没读出来：不写“已全部处理完”。没有时不带。 */
  incomplete?: true;
  /** 模型段停着、还有没做的：服务用不了或队列已暂停。核心把它们算作已追平，这里只用来不写“已全部处理完”。没有时不给。 */
  model?: { condition: "llm_stopped" | "llm_paused"; count: number };
}

/** 风险段（核心 PR 144 起报的 `risk`）。 */
export function isRisk(segment: { segment: PipelineSegment }): boolean {
  return (segment.segment as string) === "risk";
}

/**
 * 面板上画出来的段（R1-1）：风险段先不画、不给它的等待动作。核心报风险段之后，main 上的面板没有它的文案，等待动作也是错的
 * （“开始回填”会执行整项目重抽）；真正的风险一行在 `claude/gui-risk-stage`，**它合入时去掉这层过滤**（还有下面 `overall`
 * 里的同一处）。只管显示和按钮，不管推进：`hasWork`、`pipeline.run` 照旧看全部段，后台照常推进风险段。
 */
export function shownSegments(status: PipelineStatus | null): SegmentStatus[] {
  return (status?.segments ?? []).filter((segment) => !isRisk(segment));
}

/**
 * 后台现在停没停：暂停了任意一段（`paused`）、全部暂停（`allPaused`）；白跑一轮、隔一会儿再试（`resting`）；本窗口又在试（`ownRun`）。
 * `riskDone`：这一次算风险写到第几份（`riskReached`）。
 */
export interface Halt {
  paused?: boolean;
  allPaused?: boolean;
  riskDone?: number;
  resting?: boolean;
  ownRun?: boolean;
}

/**
 * 轮到算风险了：前几段都没有要做的，风险还有能做的。图谱在整理总览不挡，核对索引、补齐导航这些收尾算还有要做的。
 * 模型段不挡：它和风险各做各的，模型任务常常做很久。
 */
function riskTurn(status: PipelineStatus): SegmentStatus | null {
  const front = shownSegments(status).some(
    (segment) => segment.segment !== "llm" && segment.state !== "disabled" && (remainingOf(segment) > 0 || (segment.segment !== "graph" && isUpkeep(segment))),
  );
  const risk = status.segments.find(isRisk);
  return !front && risk && chainLeft({ ...status, segments: [risk] }, () => false, false) !== null ? risk : null;
}

/** 写给人看的风险份数，记着上一次写的。`dipped`：核心刚报了一次更小的，这一次先没跟。 */
export interface RiskMark {
  done: number;
  total: number;
  dipped: boolean;
}

/**
 * 每取到一次状态算一次：同一次算风险里份数不倒退。核心报的比上次小、总数没变，先不跟；下一次还是小，多半是规则变了、
 * 资料重抽了这类重新算，照核心报的写，不把旧的大数一直挂着。总数变了、做完了、又轮到前几段做了，都算新的一次。
 */
export function riskReached(before: RiskMark | null, status: PipelineStatus): RiskMark | null {
  const risk = riskTurn(status);
  if (!risk) {
    return null;
  }
  if (before && !before.dipped && before.total === risk.total && risk.done < before.done) {
    return { ...before, dipped: true };
  }
  return { done: risk.done, total: risk.total, dipped: false };
}

/**
 * 轮到算风险、并且真的在往下算时，风险段的份数；不是时为 null。算没算照 `chainLeft` 的判断，只看风险一段。
 * 一份资料都没有时不写。
 */
function riskCounts(status: PipelineStatus, { paused = false, riskDone = 0, resting, ownRun }: Halt): { done: number; total: number } | null {
  const risk = riskTurn(status);
  if (!risk || paused || risk.total <= 0 || chainLeft({ ...status, segments: [risk] }, () => false, false, { resting, ownRun }) === null) {
    return null;
  }
  return { done: Math.max(riskDone, risk.done), total: risk.total };
}

export function overall(status: PipelineStatus, halt: Halt = {}): Overall {
  let done = 0;
  let total = 0;
  let failed = 0;
  let consent = 0;
  let unread = 0;
  // 顶栏的数字只数面板上画出来的段（R1-1，`claude/gui-risk-stage` 合入时去掉）；是否在做（active）照核心的 caught_up。
  const segments = shownSegments(status);
  for (const segment of segments) {
    if (segment.state === "disabled") {
      continue;
    }
    done += segment.done;
    total += segment.total;
    failed += segment.failed;
    // 图谱段等重抽的资料已经数在抽取段里。
    consent += countOf(segment, segment.segment === "graph" ? CONSENT_WAITS.filter((wait) => wait !== "rules_changed") : CONSENT_WAITS);
    unread += countOf(segment, UNREAD_WAITS);
  }
  const busy = segments.some((segment) => segment.state !== "disabled" && remainingOf(segment) > 0);
  const upkeep = busy || status.caught_up ? [] : segments.filter(isUpkeep).map((segment) => segment.segment);
  const riskRules = status.segments.some((segment) => isRisk(segment) && segment.waiting?.some((wait) => wait.condition === "rules_changed"));
  const working = busy || upkeep.length > 0 || status.segments.some((segment) => isRisk(segment) && (segment.state === "queued" || segment.state === "running"));
  // 有资料的图谱放不下、风险没有更新，也要用户处理
  const others =
    Boolean(status.unpublished) ||
    segments.some((segment) => segment.state !== "disabled" && segment.waiting?.some((wait) => wait.count > 0 && !CONSENT_WAITS.includes(wait.condition) && !QUIET_WAITS.includes(wait.condition)));
  if (status.unpublished && !working) {
    return { done, total, failed, active: false, consent, ...(others ? { others } : {}), ...(riskRules ? { riskRules } : {}), upkeep, held: true };
  }
  const risk = riskCounts(status, halt);
  const model = segments.flatMap((segment) => segment.waiting ?? []).find((wait) => (wait.condition === "llm_stopped" || wait.condition === "llm_paused") && wait.count > 0);
  // 换新版以前图谱就没做完的旧项目：核心不报追平，可在等人点重抽，没有一段在做、也没有可做的
  // 全部暂停时照旧写已暂停
  const reading = status.reparse_changed;
  const waitingForReading = !working && reading !== undefined;
  const awaitingPassword = status.not_read?.awaiting_password ?? 0;
  const waitingForPassword = !working && awaitingPassword > 0;
  const resting = !working && !halt.allPaused && (consent > 0 || waitingForReading || waitingForPassword) && status.segments.every((segment) => segment.state === "disabled" || (remainingOf(segment) === 0 && segment.state !== "running" && segment.state !== "waiting_lock"));
  return { done, total, failed, active: !status.caught_up && !resting, consent, ...(others ? { others } : {}), ...(riskRules ? { riskRules } : {}), upkeep, ...(risk ? { risk } : {}), ...(model ? { model: model as Overall["model"] } : {}), ...(unread > 0 ? { unread } : {}), ...(resultsIncomplete(status) ? { incomplete: true } : {}), ...(waitingForPassword ? { awaitingPassword } : {}), ...(reading && waitingForReading ? { reading: { checking: reading.checking, registered: reading.counts?.with_registered.documents ?? 0 } } : {}) };
}

function countOf(segment: SegmentStatus, conditions: readonly WaitCondition[]): number {
  return (segment.waiting ?? []).filter((wait) => conditions.includes(wait.condition)).reduce((sum, wait) => sum + wait.count, 0);
}

/** 没有待办、却还在推进的段：摘要待补齐，或核心报运行中 / 排队中（检索索引补建时的扫描）。 */
function isUpkeep(segment: SegmentStatus): boolean {
  return (
    segment.state !== "disabled" &&
    remainingOf(segment) === 0 &&
    (segment.summary_pending === true || segment.state === "running" || segment.state === "queued")
  );
}

/** 顶栏与面板顶上的一句话：键与参数（文案在 zh-CN 里）。 */
export function overallMessage(total: Overall, paused: boolean): { key: MessageKey; vars: Record<string, string> } {
  if (total.active && total.risk && !paused) {
    return { key: "pipeline.overall.risk", vars: { done: total.risk.done.toLocaleString(), total: total.risk.total.toLocaleString() } };
  }
  if (total.active && total.upkeep.length > 0 && !paused) {
    const only = total.upkeep.length === 1 ? total.upkeep[0]! : null;
    return { key: only === "extract" || only === "graph" || only === "index" ? `pipeline.upkeep.${only}` : "pipeline.upkeep.many", vars: {} };
  }
  if (total.active) {
    return { key: paused ? "pipeline.overall.paused" : "pipeline.overall", vars: { done: total.done.toLocaleString(), total: total.total.toLocaleString() } };
  }
  if (total.consent > 0) {
    return { key: total.others ? "pipeline.consent_and_others" : "pipeline.consent", vars: { count: total.consent.toLocaleString() } };
  }
  if (total.unread && !total.held) {
    return { key: "pipeline.unread", vars: { count: total.unread.toLocaleString() } };
  }
  if (total.held) {
    // 两个原因同时在时都写：一个要改回读法或拆表，一个要全部重算。
    return { key: total.riskRules ? "pipeline.held_and_rules" : "pipeline.held", vars: {} };
  }
  if (!total.riskRules && total.incomplete) {
    return { key: "pipeline.incomplete", vars: {} };
  }
  if (!total.riskRules && total.model) {
    return { key: `pipeline.overall.${total.model.condition}`, vars: { count: total.model.count.toLocaleString() } };
  }
  if (total.awaitingPassword) {
    return { key: "pipeline.reading_password", vars: { count: total.awaitingPassword.toLocaleString() } };
  }
  if (total.reading?.checking) {
    return { key: "pipeline.reading_checking", vars: {} };
  }
  if (total.reading?.registered) {
    return { key: "pipeline.reading_registered", vars: { count: total.reading.registered.toLocaleString() } };
  }
  if (total.reading) {
    return { key: "pipeline.reading_waiting", vars: {} };
  }
  return { key: total.riskRules ? "pipeline.risk_rules" : "pipeline.caught_up", vars: {} };
}

/** 要用户同意才开始的等待条件（ADR-0045 D155）：同意的入口是 `extract run --stale` 与 `--all`；补做识别上面有人工处理过的实体的，逐份确认。 */
const CONSENT_WAITS: readonly WaitCondition[] = ["rules_changed", "backfill_required", "registered_entities"];

/** 不用人现在处理的等待：等上游做完的自己会接着做，没开模型分析是用户的选择。 */
const QUIET_WAITS: readonly WaitCondition[] = ["upstream_publication", "llm_disabled", "llm_unavailable", "llm_untested"];

/** 识别关着或没有模型时，同样的资料没有要确认的。 */
const UNREAD_WAITS: readonly WaitCondition[] = ["registered_ocr_disabled", "registered_ocr_unavailable"];

/** 规则变更后待重抽的资料数（抽取段的 `rules_changed`）；没有时为 0。实体页与图谱页据此说明浏览的是上次规则的结果。 */
export function rulesChanged(status: PipelineStatus | null): number {
  return segmentOf(status, "extract")?.waiting?.find((wait) => wait.condition === "rules_changed")?.count ?? 0;
}

/** 一段还剩多少可做的事（待办加进行中）。 */
export function remainingOf(segment: SegmentStatus): number {
  return segment.pending + segment.running;
}

export function segmentOf(status: PipelineStatus | null, name: PipelineSegment): SegmentStatus | null {
  return status?.segments.find((segment) => segment.segment === name) ?? null;
}

/**
 * 检索页的索引进度（D176）：按当前 epoch 的目标算，已发布 /（已发布 + 待办 + 进行中），向下取整到百分点；
 * 已追平、没有这一段或不适用时为 null（不提示）。
 */
export function indexPercent(status: PipelineStatus | null): number | null {
  const index = segmentOf(status, "index");
  if (!index || index.state === "disabled") {
    return null;
  }
  const left = remainingOf(index);
  if (left === 0) {
    return null;
  }
  const base = index.done + left;
  return Math.min(99, Math.floor((index.done * 100) / base));
}

/** 实体页与图谱页的提示（D175 第 6 点）：图谱段还有多少份资料的提及没整理进图谱；追平或不适用时为 null。 */
export function graphBehind(status: PipelineStatus | null): { left: number; done: number; total: number } | null {
  const graph = segmentOf(status, "graph");
  if (!graph || graph.state === "disabled") {
    return null;
  }
  const left = remainingOf(graph);
  return left === 0 ? null : { left, done: graph.done, total: graph.total };
}

/** 一段在面板上的状态：本窗口暂停了、且核心那边不是“等锁”“不适用”时显示为已暂停。 */
export type ShownState = SegmentState | "paused" | "queued";

/**
 * 一段在面板上的状态。核心的 `idle` 表示“本进程现在没在推进这一段”，还有待办时也是 `idle`；
 * 所以有待办而不在运行时显示“排队中”，只有没有待办时才是“已追平”。
 */
export function shownState(segment: SegmentStatus, paused: boolean): ShownState {
  if (paused && segment.state !== "disabled" && segment.state !== "waiting_lock") {
    return "paused";
  }
  if (segment.state === "idle" && remainingOf(segment) > 0) {
    return "queued";
  }
  return segment.state;
}

/** 失败项的最近一次尝试时间：核心没有记下（给出纪元零点）时为 null，不显示。 */
export function attemptTime(value: string): string | null {
  const at = Date.parse(value);
  return Number.isFinite(at) && at > 86_400_000 ? value : null;
}

/** 等待条件对应的动作（gui.md 第 6.16 节“等待条件”）。 */
export type WaitAction = "password" | "held" | "doctor" | "backfill" | "restale" | "registered" | "llm_settings";

export function waitAction(condition: WaitCondition): WaitAction | null {
  switch (condition) {
    case "upstream_publication":
      // 等别的资料发布，用户没有要做的。
      return null;
    case "awaiting_password":
      return "password";
    case "held":
      return "held";
    case "sandbox_unavailable":
    case "registered_ocr_disabled":
    case "registered_ocr_unavailable":
      return "doctor";
    case "backfill_required":
      return "backfill";
    case "rules_changed":
      return "restale";
    case "registered_entities":
      return "registered";
    default:
      return "llm_settings";
  }
}

/** 预计剩余的粗略写法：不到一分钟、约 N 分钟、约 N 小时；核心没给时为 null（不猜）。 */
export function etaParts(secs: number | undefined): { unit: "lt_minute" | "minutes" | "hours"; value: number } | null {
  if (secs === undefined || !Number.isFinite(secs) || secs < 0) {
    return null;
  }
  if (secs < 60) {
    return { unit: "lt_minute", value: 0 };
  }
  if (secs < 3600) {
    return { unit: "minutes", value: Math.round(secs / 60) };
  }
  return { unit: "hours", value: Math.round((secs / 3600) * 10) / 10 };
}

// —— 后台推进的节奏（gui.md 第 6.16 节） ——

/**
 * 一次 `pipeline.run` 返回之后怎么走（gui.md 第 6.16 节“后台推进”，BUG-11、BUG-28）：
 * - `wait_foreground`：让给了前台命令。让行是等待、不是失败：不重发、不加退避，等前台写命令结束的唤醒（兜底一个空闲间隔）。
 * - `again`：有推进、还没追平，或被取消（切换项目）：回到循环开头直接发下一次。
 * - `idle`：有推进并且已追平：不立即重发，等一个空闲间隔（写命令结束、窗口回到前台、切换项目时提前醒）再看状态。
 *   只信可能过时的状态会空转：追平后读到的状态还说有待办，就会连发（BUG-28）。
 * - `backoff`：调用失败，或各段处理数都是 0（别的程序占着锁、沙箱用不了、核心与状态说法对不上……）：退避再试。
 *   零进展不管说没说追平都退避，失败数不算进展；例外是这次用完了预算（`budget_reached`）：核心整段都在干活，不是空转。
 */
export function afterRun(ok: boolean, run: PipelineRun | null | undefined): "wait_foreground" | "again" | "idle" | "backoff" {
  if (!ok || !run) {
    return "backoff";
  }
  if (run.yielded) {
    return "wait_foreground";
  }
  if (run.interrupted) {
    return "again";
  }
  // 用完了预算也算在干活：核心一轮有进展就推到预算用完，没进展才提前收（单项的图谱投影或索引跨片时处理数可能是 0）。
  // 某一段若每次都用满预算却始终推不动，runLoop 连续 BUDGET_ONLY_LIMIT 次之后改按没进展退避（BUG-29）。
  if (run.reparse_changed && !run.segments.some((segment) =>
    segment.remaining > 0 || segment.state === "running" || segment.state === "waiting_lock",
  )) {
    return "idle";
  }
  const progressed = run.segments.some((segment) => segment.processed > 0) || run.budget_reached === true;
  if (!progressed) {
    return "backoff";
  }
  return run.caught_up ? "idle" : "again";
}

/** 锁被别的程序占着或调用失败时的退避：5 秒起，翻倍，至多 60 秒。 */
export function nextBackoff(previous: number): number {
  return previous === 0 ? 5000 : Math.min(previous * 2, 60000);
}

/**
 * 调用成功、什么也没推进，却还有活排着（不是等锁、不是等用户、不是再跑也做不了，也没被暂停）：隔 5 秒就再试，不越等越久。
 * 只看这次调用自己的返回；状态说法由 runLoop 另外核对，两边都说有才算，免得过时的状态引起空转。
 */
export function leftQueued(run: PipelineRun | null | undefined, paused: (segment: SegmentRun) => boolean = () => false): boolean {
  return (run?.segments ?? []).some(
    (segment) =>
      !paused(segment) && segment.blocked === undefined && segment.remaining > 0 && (segment.state === "queued" || segment.state === "running"),
  );
}

/** 有活排着却一直推不动，连着只等 5 秒的次数。再推不动就照常翻倍退避，不长期占着机器。 */
export const QUEUED_RETRY_LIMIT = 6;

export interface RunOutcome {
  ok: boolean;
  data?: PipelineRun | null;
  error?: { message: string };
}

/** 后台白跑一轮的原因：调用失败、别的程序占着，或没有进展。 */
export interface Stall {
  why: "error" | "lock" | "idle";
  message?: string;
}

export function stallOf(outcome: RunOutcome): Stall {
  if (!outcome.ok) {
    return { why: "error", ...(outcome.error ? { message: outcome.error.message } : {}) };
  }
  return { why: outcome.data?.segments.some((segment) => segment.state === "waiting_lock") ? "lock" : "idle" };
}

/** 后台推进循环要的几样（pipeline-state.svelte.ts 接上真实的状态、调用与可唤醒的睡眠；测试接假时钟）。 */
export interface LoopDeps {
  stopped(): boolean;
  /** 能发调用：有数据来源、有当前项目、没有整体暂停、本窗口没有写命令在跑。 */
  ready(): boolean;
  /** 取一次状态。`after` 为真表示刚做完一件事：正有一次在取时，取完要再取，不然读到的是做完之前的。 */
  refresh(after?: boolean): Promise<void>;
  /** 按刚取到的状态，没暂停的段里还有可做的事。 */
  hasWork(): boolean;
  /** 这一段暂停了没有，风险段也会问到；没给时当作都没暂停。 */
  paused?(segment: SegmentRun): boolean;
  run(): Promise<RunOutcome>;
  /** 一轮跑完，接下来怎么走：白跑了（`backoff`）的，页面要写原因，不再说正在做。 */
  turned?(next: ReturnType<typeof afterRun>, outcome: RunOutcome): void;
  /** 界面自己处理时出错：循环接着走，这里负责告诉用户。 */
  failed?(message: string): void;
  /** 睡 ms 毫秒；写命令结束、窗口回到前台、切换项目时提前醒。 */
  sleep(ms: number): Promise<void>;
}

/** 空闲时多久看一次状态。 */
export const IDLE_MS = 5000;

/**
 * 用满预算却零进展的调用，连续 BUDGET_ONLY_LIMIT 次之后（第 4 次起）改按没进展退避（BUG-29）：某一段每次都用满预算却始终推不动时，
 * 不再每 30 秒推一次、让机器一直忙。任何一次有处理数就重新计。
 */
export const BUDGET_ONLY_LIMIT = 3;

/** 这次调用用满了预算、却各段处理数都是 0（没中断、没让行）。 */
export function budgetOnly(run: PipelineRun | null | undefined): boolean {
  return (
    run !== null &&
    run !== undefined &&
    run.budget_reached === true &&
    !run.yielded &&
    !run.interrupted &&
    !run.segments.some((segment) => segment.processed > 0)
  );
}

/** 后台推进的循环（gui.md 第 6.16 节“后台推进”）：每一步按上一次 `pipeline.run` 自己的返回决定，不只信状态（BUG-28）。 */
export async function runLoop(deps: LoopDeps): Promise<void> {
  let backoff = 0;
  let budgetStreak = 0;
  let queuedStreak = 0;
  while (!deps.stopped()) {
    try {
      if (!deps.ready()) {
        // 前台写命令在跑：不发调用（Rust 一侧已让后台让行），等它结束时唤醒。
        await deps.sleep(IDLE_MS);
        continue;
      }
      await deps.refresh();
      if (!deps.hasWork()) {
        backoff = 0;
        await deps.sleep(IDLE_MS);
        continue;
      }
      // 取状态的时候可能换到了要升级的项目，或开始了前台写命令：再核一次，回到开头等。
      if (deps.stopped() || !deps.ready()) {
        continue;
      }
      const outcome = await deps.run();
      if (deps.stopped()) {
        break;
      }
      await deps.refresh(true);
      // 让行（yielded，前台写命令让后台让出）不算进去，也不清零（BUG-29）。
      if (!(outcome.ok && outcome.data?.yielded)) {
        budgetStreak = outcome.ok && budgetOnly(outcome.data) ? budgetStreak + 1 : 0;
      }
      // 连续用满预算却推不动：超过上限后按没进展退避（BUG-29）。
      const next = budgetStreak > BUDGET_ONLY_LIMIT ? "backoff" : afterRun(outcome.ok, outcome.data);
      deps.turned?.(next, outcome);
      if (next === "backoff") {
        // 调用失败、等锁，或什么也没推进：退避再试（5 秒起翻倍，至多 60 秒）。还有活排着时先只等 5 秒，连着几次推不动才翻倍。
        const queued = outcome.ok && leftQueued(outcome.data, (segment) => deps.paused?.(segment) ?? false) && deps.hasWork();
        queuedStreak = queued ? queuedStreak + 1 : 0;
        backoff = nextBackoff(queued && queuedStreak <= QUEUED_RETRY_LIMIT ? 0 : backoff);
        await deps.sleep(backoff);
        continue;
      }
      backoff = 0;
      queuedStreak = 0;
      if (next === "wait_foreground" || next === "idle") {
        // 让给了前台命令，或已追平：等唤醒，至多一个空闲间隔，醒来先看状态再决定。
        await deps.sleep(IDLE_MS);
      }
      // 还有待办（或被取消、改跟新项目）：不经过定时器，直接回到循环开头。
    } catch (error) {
      // 处理结果时出错（界面自己的错）：不能让整个循环停在这里，不然后面的资料一直排着。给页面与提示各说一声，退避后接着推进；
      // 出错的原文只进控制台。
      console.error(error);
      backoff = nextBackoff(backoff);
      const message = t("pipeline.loop_error");
      for (const tell of [() => deps.turned?.("backoff", { ok: false, error: { message } }), () => deps.failed?.(message)]) {
        try {
          tell();
        } catch (again) {
          console.error(again);
        }
      }
      await deps.sleep(backoff);
    }
  }
}

/**
 * 没暂停的段里还有可做的事（等锁的段不算：别的程序在处理，靠退避再试）。
 * 只剩导航摘要待补齐（`summary_pending`，老项目升级后）时待办与进行中都是 0，也要调用 `pipeline.run` 才会补齐。
 * 核心说在排队的也算：只剩跨资料的风险、索引正在重建时，待办同样是 0。
 */
export function hasWork(status: PipelineStatus | null, paused: (segment: PipelineSegment) => boolean): boolean {
  return (status?.segments ?? []).some(
    (segment) =>
      !paused(segment.segment) &&
      segment.state !== "disabled" &&
      segment.state !== "waiting_lock" &&
      (remainingOf(segment) > 0 || segment.summary_pending === true || segment.state === "queued" || segment.resumable === true),
  );
}

/** 还有导航摘要没补齐（任一段的 `summary_pending`）；补齐后资料页的导航要重取一次分面。 */
export function summaryPending(status: PipelineStatus | null): boolean {
  return (status?.segments ?? []).some((segment) => segment.summary_pending === true);
}

// —— 数据来源 ——

export interface PipelineSource {
  kind: "core" | "mock";
  status(): Promise<Outcome<PipelineStatus>>;
  run(params: PipelineRunParams, token?: string): Promise<Outcome<PipelineRun>>;
  failures(params: PipelineFailuresParams): Promise<Outcome<PipelineFailures>>;
  retry(params: PipelineRetryParams): Promise<Outcome<PipelineRetryResult>>;
}

/** 流水线要的核心命令：缺一条就不用核心来源。 */
export const PIPELINE_COMMANDS = ["pipeline.status", "pipeline.run", "pipeline.failures", "pipeline.retry"] as const;

type Call = <T>(name: (typeof PIPELINE_COMMANDS)[number], params: object, token?: string) => Promise<Outcome<T>>;

/**
 * 核心来源。`poll` 给后台循环用的两条（`pipeline status` 与 `pipeline run`）：界面定时发，不是用户发起的，
 * 不让后端引擎池的闲置计时重新开始（负责人 2026-12-17 定）。失败项与重试是用户点的，用 `call`。
 */
export function coreSource(call: Call, scope: <P extends object>(params: P) => P, poll: Call = call): PipelineSource {
  return {
    kind: "core",
    status: () => poll<PipelineStatus>("pipeline.status", scope({})),
    run: (params, token) => poll<PipelineRun>("pipeline.run", scope({ ...params }), token),
    failures: (params) => call<PipelineFailures>("pipeline.failures", scope({ ...params })),
    retry: (params) => call<PipelineRetryResult>("pipeline.retry", scope({ ...params })),
  };
}

// —— 模拟（只在走查构建里） ——

interface MockSegment {
  segment: PipelineSegment;
  unit: SegmentUnit;
  total: number;
  done: number;
  /** 每次推进完成多少。 */
  step: number;
  failures: PipelineFailure[];
  waiting: WaitCount[];
  disabled?: boolean;
}

function ok<T>(data: T): Outcome<T> {
  return { ok: true, data, notices: [], suggestions: [] };
}

const MOCK_NAMES = [
  "割接方案（终版）.docx",
  "核心交换机配置备份.txt",
  "账号台账 2026.xlsx",
  "<script>alert(1)</script>.html",
  "RLO\u202etxt.exe",
  "访谈纪要-运维部.md",
];

function mockFailures(segment: PipelineSegment, reasons: [string, string][], count: number): PipelineFailure[] {
  const items: PipelineFailure[] = [];
  for (let index = 0; index < count; index += 1) {
    const [reason, reason_text] = reasons[index % reasons.length]!;
    items.push({
      document_id: `doc_${segment.padEnd(8, "0")}${index.toString(16).padStart(24, "0")}`,
      ...(index % 5 === 4 ? {} : { file_name: MOCK_NAMES[index % MOCK_NAMES.length]! }),
      reason,
      reason_text,
      last_attempt_at: new Date(Date.UTC(2026, 11, 13, 9, index, 0)).toISOString(),
      attempts: 1 + (index % 2),
      retryable: reason !== "unsupported",
      ...(segment === "index" ? { channel: "ir" } : {}),
    });
  }
  return items;
}

/** 走查用的模拟来源：每次 `status`、`run` 都往前推一点，几轮之后追平；失败项可以重试。 */
export function mockSource(delayMs = 600): PipelineSource {
  const segments: MockSegment[] = [
    {
      segment: "parse",
      unit: "document",
      total: 3600,
      done: 1240,
      step: 180,
      failures: mockFailures("parse", [["parse_error", "文件内容损坏，无法解析"], ["timeout", "解析超时"]], 7),
      waiting: [{ condition: "awaiting_password", count: 3 }, { condition: "held", count: 1 }],
    },
    { segment: "extract", unit: "document", total: 3600, done: 900, step: 220, failures: [], waiting: [{ condition: "rules_changed", count: 0 }] },
    {
      segment: "graph",
      unit: "document",
      total: 3600,
      done: 640,
      step: 200,
      failures: mockFailures("graph", [["failed", "发布实体时出错"]], 2),
      waiting: [],
    },
    {
      segment: "index",
      unit: "index_target",
      total: 9200,
      done: 2100,
      step: 700,
      failures: mockFailures("index", [["ir_unreadable", "解析结果不可读或不完整"], ["target_too_large", "单个目标超出上限"]], 3),
      waiting: [],
    },
    { segment: "llm", unit: "llm_job", total: 0, done: 0, step: 0, failures: [], waiting: [{ condition: "llm_disabled", count: 0 }], disabled: true },
  ];
  let ticks = 0;

  const advance = (only?: PipelineSegment[]): SegmentRun[] =>
    segments.map((entry) => {
      const before = entry.done;
      const allowed = !entry.disabled && (only === undefined || only.length === 0 || only.includes(entry.segment));
      if (allowed) {
        const upstreamDone = segments[SEGMENTS.indexOf(entry.segment) - 1];
        // 下游不超过上游已处理到的（上游失败的项当作已到达下游，否则永远追不平）
        const cap =
          upstreamDone && entry.unit === "document" && upstreamDone.unit === "document"
            ? upstreamDone.done + upstreamDone.failures.length
            : entry.total;
        entry.done = Math.min(entry.done + entry.step, cap, entry.total - entry.failures.length);
      }
      return {
        segment: entry.segment,
        processed: entry.done - before,
        failed: 0,
        remaining: Math.max(0, entry.total - entry.done - entry.failures.length),
        state: entry.disabled ? "disabled" : entry.total - entry.done - entry.failures.length > 0 ? "running" : "idle",
        waiting: entry.waiting,
      };
    });

  const statusNow = (): PipelineStatus => {
    const shown = segments.map((entry): SegmentStatus => {
      const left = Math.max(0, entry.total - entry.done - entry.failures.length);
      const running = left > 0 ? Math.min(left, 12) : 0;
      const byReason = new Map<string, number>();
      for (const failure of entry.failures) {
        byReason.set(failure.reason, (byReason.get(failure.reason) ?? 0) + 1);
      }
      const state: SegmentState = entry.disabled
        ? "disabled"
        : entry.segment === "extract" && ticks % 7 === 3
          ? "waiting_lock"
          : left > 0
            ? "running"
            : entry.waiting.length > 0
              ? "waiting"
              : "idle";
      return {
        segment: entry.segment,
        unit: entry.unit,
        state,
        total: entry.total,
        done: entry.done,
        running,
        pending: left - running,
        failed: entry.failures.length,
        failed_by_reason: [...byReason].map(([reason, count]) => ({ reason, count })),
        waiting: entry.waiting,
        ...(left > 0 && ticks > 0 ? { rate_per_min: entry.step * 12, eta_secs: Math.round((left / (entry.step * 12)) * 60) } : {}),
      };
    });
    return { caught_up: shown.every((segment) => remainingOf(segment) === 0), segments: shown };
  };

  return {
    kind: "mock",
    status: async () => ok(statusNow()),
    run: async (params) => {
      ticks += 1;
      await new Promise((resolve) => setTimeout(resolve, delayMs));
      const runs = advance(params.segment);
      const status = statusNow();
      return ok({ segments: runs, caught_up: status.caught_up, budget_reached: !status.caught_up });
    },
    failures: async (params) => {
      const entry = segments.find((item) => item.segment === params.segment);
      const items = (entry?.failures ?? []).filter((item) => !params.reason?.length || params.reason.includes(item.reason));
      return ok({ segment: params.segment, items });
    },
    retry: async (params) => {
      const entry = segments.find((item) => item.segment === params.segment);
      if (!entry) {
        return ok({ segment: params.segment, requeued: 0 });
      }
      const before = entry.failures.length;
      if ("all" in params) {
        entry.failures = entry.failures.filter((item) => !item.retryable);
      } else if ("doc" in params) {
        entry.failures = entry.failures.filter((item) => !item.retryable || !params.doc.includes(item.document_id));
      } else {
        entry.failures = entry.failures.filter((item) => !item.retryable || !params.reason.includes(item.reason));
      }
      return ok({ segment: params.segment, requeued: before - entry.failures.length });
    },
  };
}
