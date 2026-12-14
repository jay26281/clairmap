// 后台流水线（gui.md 第 6.16 节，ADR-0052 D174–D176，command-api.md 第 18 节）：契约的形状、界面要的换算，以及数据来源。
//
// - 核心：经 `run_command` 调用 pipeline.*（项目作用域）。核心开放这几条命令之后，在 `COMMANDS` 里登记它们并换成 `coreSource`。
// - 模拟：只在 `vite build --mode pipeline-mock` 的走查构建里可用（__PIPELINE_MOCK__），正常构建里被摇树去掉；
//   按契约的形状给出逐步推进的进度、几种等待条件与失败项，用于先把面板、顶栏、检索与实体页的提示做完。
// 两者都没有时没有来源：面板退回原来的写法（本窗口任务与最近批次），加一句“待核心更新”。

import type { Outcome } from "./ipc";

export type PipelineSegment = "parse" | "extract" | "graph" | "risk" | "index" | "llm";
/** 段的顺序与核心一致：风险段排在图谱与检索索引之间。旧核心不报风险段时面板就没有这一行。 */
export const SEGMENTS: readonly PipelineSegment[] = ["parse", "extract", "graph", "risk", "index", "llm"];

export type SegmentUnit = "document" | "index_target" | "llm_job";
export type SegmentState = "running" | "waiting_lock" | "waiting" | "queued" | "idle" | "disabled";
export type WaitCondition =
  | "awaiting_password"
  | "held"
  | "sandbox_unavailable"
  | "llm_disabled"
  | "llm_unavailable"
  | "llm_untested"
  | "backfill_required"
  | "rules_changed";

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
  running: number;
  pending: number;
  failed: number;
  failed_by_reason?: ReasonCount[];
  waiting?: WaitCount[];
  rate_per_min?: number;
  eta_secs?: number;
  summary_pending?: boolean;
}

export interface PipelineStatus {
  caught_up: boolean;
  segments: SegmentStatus[];
}

export interface SegmentRun {
  segment: PipelineSegment;
  processed: number;
  failed: number;
  remaining: number;
  state: SegmentState;
  op_id?: string;
  waiting?: WaitCount[];
}

export interface PipelineRun {
  segments: SegmentRun[];
  caught_up: boolean;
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
  /** 还有可做的待办（等待条件与失败不算）。 */
  active: boolean;
  /** 等用户同意才开始的资料数（规则变更待重抽、升级后待回填）：核心把它们算作已追平，界面单独提示。 */
  consent: number;
}

export function overall(status: PipelineStatus): Overall {
  let done = 0;
  let total = 0;
  let failed = 0;
  let consent = 0;
  for (const segment of status.segments) {
    if (segment.state === "disabled") {
      continue;
    }
    done += segment.done;
    total += segment.total;
    failed += segment.failed;
    consent += (segment.waiting ?? []).filter((wait) => CONSENT_WAITS.includes(wait.condition)).reduce((sum, wait) => sum + wait.count, 0);
  }
  return { done, total, failed, active: !status.caught_up, consent };
}

/** 要用户同意才开始的等待条件（ADR-0045 D155）：同意的入口是 `extract run --stale` 与 `--all`，风险段是 `finding run --stale` 与 `--all`。 */
const CONSENT_WAITS: readonly WaitCondition[] = ["rules_changed", "backfill_required"];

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

/**
 * 等待条件对应的动作（gui.md 第 6.16 节“等待条件”）。回填与重算按段区分：抽取段是 `extract run --all` / `--stale`，
 * 风险段是 `finding run --all`（已有图谱还没做风险分析）与 `--stale`（风险规则已更新）。
 */
export type WaitAction = "password" | "held" | "doctor" | "backfill" | "restale" | "risk_all" | "risk_stale" | "llm_settings";

export function waitAction(condition: WaitCondition, segment?: PipelineSegment): WaitAction {
  switch (condition) {
    case "awaiting_password":
      return "password";
    case "held":
      return "held";
    case "sandbox_unavailable":
      return "doctor";
    case "backfill_required":
      return segment === "risk" ? "risk_all" : "backfill";
    case "rules_changed":
      return segment === "risk" ? "risk_stale" : "restale";
    default:
      return "llm_settings";
  }
}

/** 要用户点了才开始的动作（D155）：点按钮即同意，不再弹确认框；有长操作在跑时不可点。 */
export function consentAction(action: WaitAction): boolean {
  return action === "backfill" || action === "restale" || action === "risk_all" || action === "risk_stale";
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

/** 锁被别的程序占着或调用失败时的退避：5 秒起，翻倍，至多 60 秒。 */
export function nextBackoff(previous: number): number {
  return previous === 0 ? 5000 : Math.min(previous * 2, 60000);
}

/**
 * 没暂停的段里还有可做的事（等锁的段不算：别的程序在处理，靠退避再试）。
 * 只剩导航摘要待补齐（`summary_pending`，老项目升级后）时待办与进行中都是 0，也要调用 `pipeline.run` 才会补齐；
 * 风险段在用户同意之后、待办还没登记时也是 0，核心报 `queued`，同样要调用。
 */
export function hasWork(status: PipelineStatus | null, paused: (segment: PipelineSegment) => boolean): boolean {
  return (status?.segments ?? []).some(
    (segment) =>
      !paused(segment.segment) &&
      segment.state !== "disabled" &&
      segment.state !== "waiting_lock" &&
      (remainingOf(segment) > 0 || segment.summary_pending === true || segment.state === "queued"),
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

export function coreSource(call: Call, scope: <P extends object>(params: P) => P): PipelineSource {
  return {
    kind: "core",
    status: () => call<PipelineStatus>("pipeline.status", scope({})),
    run: (params, token) => call<PipelineRun>("pipeline.run", scope({ ...params }), token),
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
      segment: "risk",
      unit: "document",
      total: 3600,
      done: 300,
      step: 160,
      failures: mockFailures("risk", [["risk_failed", "风险分析时出错"]], 1),
      waiting: [{ condition: "backfill_required", count: 420 }, { condition: "rules_changed", count: 37 }],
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
