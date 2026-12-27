// 发现页与概览怎么跟着后台走：什么时候重读、后台还在不在往下做、停着的话为什么。两页同一套判断。
import { onDestroy, untrack } from "svelte";
import type { HaltReason, Hand } from "./findings";
import { chainLeft, type PipelineStatus, riskProgress } from "./pipeline";
import { anyPaused, currentStall, currentStatus, freshPipeline, isPaused, pipeline } from "./pipeline-state.svelte";
import { app } from "./state.svelte";

/** 活没做完而后台停着。 */
export interface Halt {
  why: HaltReason;
  /** 核心给的失败原因。 */
  message?: string;
  /** 还剩多少份；0 表示只剩跨资料的或图谱收尾。 */
  left: number;
  /** 抽取与图谱都做完了，只剩风险：可以直接在这一页接着算。 */
  riskOnly: boolean;
}

export interface RiskFollow {
  /** 本窗口正在重抽当前项目的资料。 */
  readonly extracting: boolean;
  /** 手里的覆盖还算不算数。页面写哪一步、画不画回执，都只看这一个。 */
  readonly hand: Hand;
  /** 抽取、图谱、风险还在往下做时还剩多少份（0 表示在做、但说不出份数）；停着时为 null。 */
  readonly left: number | null;
  readonly halt: Halt | null;
  /** 每一趟读覆盖，发出之前叫一次；回来时（不论读没读到）叫 `end`。读到了就把 `mark` 和结果记在一起。 */
  begin(): Reading;
  /** 没读到新结果时用户点的重新读取。 */
  retry(): void;
}

export interface Reading {
  /** 第几趟；重抽当中发出的为 0，读到什么都算旧的。 */
  readonly mark: number;
  end(): void;
}

/** 后台还剩多少份在往下做，停着时为 null（`chainLeft`）：发现页、概览与实体页同一个判断。 */
export function backgroundLeft(): number | null {
  return chainLeft(currentStatus(), isPaused, anyPaused(), { resting: currentStall() !== null, ownRun: pipeline.running });
}

/**
 * 实体数还会变：抽取、图谱、风险还在往下做，或还有资料在解析。索引不改变实体，不算；等口令、解析失败、暂停了的也不算。
 * 只给实体总数用，别处照 `backgroundLeft`。
 */
export function entitiesMoving(): boolean {
  const status = currentStatus();
  const parse = status?.segments.find((segment) => segment.segment === "parse");
  // 解析照抽取的规矩判断在不在做
  const parsing = status && parse ? chainLeft({ ...status, segments: [{ ...parse, segment: "extract" }] }, () => isPaused("parse"), false, { resting: currentStall() !== null, ownRun: pipeline.running }) : null;
  return parsing !== null || backgroundLeft() !== null;
}

/** 重读没读到，隔多久自动再试一次。 */
const REREAD_MS = 5000;

const unpaused = (): boolean => false;

function haltOf(status: PipelineStatus | null): Omit<Halt, "why"> | null {
  // 不管暂停与退避，还有没有没做完的
  const left = chainLeft(status, unpaused, false);
  if (!status || left === null) {
    return null;
  }
  const upstream = { ...status, segments: status.segments.filter((segment) => (segment.segment as string) !== "risk") };
  return { left, riskOnly: chainLeft(upstream, unpaused, false) === null };
}

/**
 * 在组件初始化时调用。重抽结束、后台做到下一步了就叫 `reread`，不用离开再回来；`held` 是手里的覆盖是哪一趟读到的，
 * 从没读到过为 null；`failed` 是最近一次有没有没读到。没读到就自动再试一次，还不行就照实说没读到。
 *
 * 重抽一结束，手里的覆盖就算旧的，在那以后才开始的一趟读成功了才算新的；结束以前发出、结束以后才回来的不算。
 * 后台往前走了而没读到的也一样。旧的时候不管它说的是哪一步，都不给。
 */
export function followRisk(reread: () => Promise<void>, held: () => number | null, failed: () => boolean): RiskFollow {
  let catching = $state(0);
  let marks = 0;
  let open = 0;
  /** 还没回来的有几趟（`open` 的响应式副本：发读的地方可能在副作用里，只写不读）。 */
  let reading = $state(0);
  /** 这一趟及以前读到的都是旧的。 */
  let staleUpTo = $state(0);
  let alive = true;
  onDestroy(() => {
    alive = false;
  });
  const extracting = $derived(app.job?.kind === "extract" && app.job.projectId === app.currentId);
  const stall = $derived(currentStall());
  const moving = $derived(backgroundLeft());
  const hand = $derived.by((): Hand => {
    const mark = held();
    if (mark === null ? !failed() : mark > staleUpTo) {
      return "new";
    }
    return catching > 0 || reading > 0 ? "reading" : "unread";
  });
  // 手里的还算数、正在换成下一步的：这一刻也算在做
  const left = $derived(moving ?? (catching > 0 && hand === "new" ? 0 : null));
  const halt = $derived.by((): Halt | null => {
    if (left !== null || extracting) {
      return null;
    }
    const rest = haltOf(currentStatus());
    if (!rest) {
      return null;
    }
    const paused = chainLeft(currentStatus(), isPaused, anyPaused()) === null;
    return paused || !stall ? { why: "paused", ...rest } : { ...stall, ...rest };
  });

  async function catchUp(ended: boolean): Promise<void> {
    const before = marks;
    const missed = (): boolean => failed() && (held() ?? 0) <= before;
    catching += 1;
    try {
      if (ended) {
        // 手里的状态可能是重抽中途取的：先换成结束以后的，才知道后面还有没有在做
        await freshPipeline();
      }
      await reread();
      if (missed() && alive) {
        await new Promise((resolve) => setTimeout(resolve, REREAD_MS));
        if (alive) {
          await reread();
        }
      }
      if (missed()) {
        staleUpTo = Math.max(staleUpTo, before);
      }
    } finally {
      catching -= 1;
    }
  }

  let seen: { project: string | null; progress: string | null; extracting: boolean } | null = null;
  $effect(() => {
    const now = { project: app.currentId, progress: riskProgress(currentStatus(), pipeline.riskRuns), extracting };
    const before = seen;
    seen = now;
    if (extracting && !before?.extracting) {
      staleUpTo = marks;
    }
    if (!before || before.project !== now.project) {
      return;
    }
    if (now.progress === null) {
      now.progress = before.progress;
    }
    const ended = before.extracting && !now.extracting;
    if (ended || (before.progress !== null && before.progress !== now.progress)) {
      untrack(() => void catchUp(ended));
    } else if (before.progress !== now.progress) {
      // 第一次取到状态：打开页面时读的结果可能比它早，悄悄再读一次
      untrack(() => void reread());
    }
  });

  return {
    get extracting() {
      return extracting;
    },
    get hand() {
      return hand;
    },
    get left() {
      return left;
    },
    get halt() {
      return halt;
    },
    begin() {
      marks += 1;
      open += 1;
      reading = open;
      let done = false;
      return {
        mark: untrack(() => extracting) ? 0 : marks,
        end() {
          if (!done) {
            done = true;
            open -= 1;
            reading = open;
          }
        },
      };
    },
    retry() {
      void catchUp(false);
    },
  };
}
