// 发现页与概览怎么跟着后台走：什么时候重读、后台还在不在往下做、停着的话为什么。两页同一套判断。
import { onDestroy, untrack } from "svelte";
import type { HaltReason } from "./findings";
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
  /** 重抽刚结束、新结果还没读到：手里的覆盖是点之前的，不能据它再叫用户点重抽。 */
  readonly settling: boolean;
  /** 抽取、图谱、风险还在往下做时还剩多少份（0 表示在做、但说不出份数）；停着时为 null。 */
  readonly left: number | null;
  readonly halt: Halt | null;
  /** 没读到新结果时用户点的重新读取。 */
  retry(): void;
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
 * 在组件初始化时调用。重抽结束、后台做到下一步了就叫 `reread`，不用离开再回来；`failed` 是最近一次有没有没读到。
 * 换到新结果之前手里的覆盖是旧的，这一刻也算“在做”，免得露出已经过时的下一步；没读到就自动再试一次，
 * 还不行就照实说没读到。
 */
export function followRisk(reread: () => Promise<void>, failed: () => boolean): RiskFollow {
  let catching = $state(0);
  let settling = $state(0);
  let missed = $state(false);
  let alive = true;
  onDestroy(() => {
    alive = false;
  });
  const extracting = $derived(app.job?.kind === "extract" && app.job.projectId === app.currentId);
  const stall = $derived(currentStall());
  const moving = $derived(chainLeft(currentStatus(), isPaused, anyPaused(), { resting: stall !== null, ownRun: pipeline.running }));
  const left = $derived(moving ?? (catching > 0 ? 0 : null));
  const halt = $derived.by((): Halt | null => {
    if (left !== null || extracting) {
      return null;
    }
    if (missed && failed()) {
      return { why: "unread", left: 0, riskOnly: false };
    }
    const rest = haltOf(currentStatus());
    if (!rest) {
      return null;
    }
    const paused = chainLeft(currentStatus(), isPaused, anyPaused()) === null;
    return paused || !stall ? { why: "paused", ...rest } : { ...stall, ...rest };
  });

  async function catchUp(ended: boolean): Promise<void> {
    catching += 1;
    settling += ended ? 1 : 0;
    try {
      if (ended) {
        // 手里的状态可能是重抽中途取的：先换成结束以后的，才知道后面还有没有在做
        await freshPipeline();
      }
      await reread();
      if (failed() && alive) {
        await new Promise((resolve) => setTimeout(resolve, REREAD_MS));
        if (alive) {
          await reread();
        }
      }
      missed = failed();
    } finally {
      catching -= 1;
      settling -= ended ? 1 : 0;
    }
  }

  let seen: { project: string | null; progress: string | null; extracting: boolean } | null = null;
  $effect(() => {
    const now = { project: app.currentId, progress: riskProgress(currentStatus(), pipeline.riskRuns), extracting };
    const before = seen;
    seen = now;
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
    get settling() {
      return settling > 0;
    },
    get left() {
      return left;
    },
    get halt() {
      return halt;
    },
    retry() {
      void catchUp(false);
    },
  };
}
