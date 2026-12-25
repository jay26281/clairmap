// 发现页与概览怎么跟着后台走：什么时候重读、后台还在不在往下做。两页同一套判断。
import { untrack } from "svelte";
import { chainLeft, riskProgress } from "./pipeline";
import { anyPaused, currentStatus, freshPipeline, isPaused, pipeline } from "./pipeline-state.svelte";
import { app } from "./state.svelte";

export interface RiskFollow {
  /** 本窗口正在重抽当前项目的资料。 */
  readonly extracting: boolean;
  /** 抽取、图谱、风险还在往下做时还剩多少份（0 表示在做、但说不出份数）；停着时为 null。 */
  readonly left: number | null;
}

/**
 * 在组件初始化时调用。重抽结束、后台做到下一步了就叫 `reread`，不用离开再回来。
 * 换到新结果之前手里的覆盖是旧的，这一刻也算“在做”，免得露出已经过时的下一步。
 */
export function followRisk(reread: () => Promise<void>): RiskFollow {
  let catching = $state(0);
  const extracting = $derived(app.job?.kind === "extract" && app.job.projectId === app.currentId);
  const left = $derived(chainLeft(currentStatus(), isPaused, anyPaused()));

  async function catchUp(ended: boolean): Promise<void> {
    catching += 1;
    try {
      if (ended) {
        // 手里的状态可能是重抽中途取的：先换成结束以后的，才知道后面还有没有在做
        await freshPipeline();
      }
      await reread();
    } finally {
      catching -= 1;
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
    }
  });

  return {
    get extracting() {
      return extracting;
    },
    get left() {
      return left ?? (catching > 0 ? 0 : null);
    },
  };
}
