// 后台流水线在界面里的共享状态（gui.md 第 6.16 节）：当前项目的 `pipeline.status`、本窗口的暂停，以及刷新节奏。
// 面板开着时每 2 秒刷新，关着时随顶栏每 5 秒；切换项目立即重取。暂停是本窗口这次打开期间的会话状态，不持久化。

import { app, cancelCall, onWriteDone, withProject } from "./state.svelte";
import { hasWork, mockSource, nextBackoff, SEGMENTS, type PipelineSegment, type PipelineSource, type PipelineStatus } from "./pipeline";
import type { Outcome } from "./ipc";

let mock: PipelineSource | null = null;

/**
 * 流水线的数据来源：走查构建（--mode pipeline-mock）用模拟；核心开放 pipeline.* 后在这里换成 `coreSource`
 * （同时把四条命令登记进 `COMMANDS`）。都没有时为 null：面板退回原来的写法，顶栏、检索与实体页不显示进度。
 */
export function pipelineSource(): PipelineSource | null {
  if (__PIPELINE_MOCK__) {
    mock ??= mockSource();
    return mock;
  }
  return null;
}

export const pipeline = $state({
  status: null as PipelineStatus | null,
  /** 取状态的项目：切换项目后旧状态不再显示。 */
  projectId: null as string | null,
  /** 本窗口暂停了的段（会话状态）。 */
  paused: {} as Partial<Record<PipelineSegment, boolean>>,
  /** 失败列表或重试之后要求立即刷新。 */
  stamp: 0,
});

/** 当前项目的状态；项目刚切换、还没取到时为 null。 */
export function currentStatus(): PipelineStatus | null {
  return pipeline.projectId === app.currentId ? pipeline.status : null;
}

export function isPaused(segment: PipelineSegment): boolean {
  return pipeline.paused[segment] === true;
}

export function allPaused(): boolean {
  return SEGMENTS.every((segment) => isPaused(segment));
}

export function setPaused(segment: PipelineSegment, paused: boolean): void {
  pipeline.paused = { ...pipeline.paused, [segment]: paused };
}

export function setAllPaused(paused: boolean): void {
  pipeline.paused = Object.fromEntries(SEGMENTS.map((segment) => [segment, paused]));
}

/** 没有暂停的段（交给 `pipeline.run` 的 `segment`）；全都没暂停时为空，表示全部。 */
export function activeSegments(): PipelineSegment[] {
  const active = SEGMENTS.filter((segment) => !isPaused(segment));
  return active.length === SEGMENTS.length ? [] : active;
}

let inflight = false;

/** 取一次当前项目的状态。 */
export async function refreshPipeline(): Promise<Outcome<PipelineStatus> | null> {
  const source = pipelineSource();
  const project = app.currentId;
  if (!source || project === null || inflight) {
    return null;
  }
  inflight = true;
  try {
    const outcome = await source.status();
    if (app.currentId === project && outcome.data) {
      pipeline.status = outcome.data;
      pipeline.projectId = project;
    }
    return outcome;
  } finally {
    inflight = false;
  }
}

/** 刷新间隔：面板开着 2 秒，关着 5 秒。 */
export function refreshInterval(panelOpen: boolean): number {
  return panelOpen ? 2000 : 5000;
}

/** 在 App 里调用一次：按面板开关的节奏刷新，切换项目时立即重取。返回清理函数。 */
export function watchPipeline(): () => void {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let stopped = false;
  const tick = async (): Promise<void> => {
    await refreshPipeline();
    if (!stopped) {
      timer = setTimeout(() => void tick(), refreshInterval(app.overlay === "activity"));
    }
  };
  void tick();
  return () => {
    stopped = true;
    if (timer) {
      clearTimeout(timer);
    }
  };
}

// —— 后台推进（gui.md 第 6.16 节“后台推进”，ADR-0052 D174 第 4 点） ——
//
// 推进的循环在这里：每次经 `run_command` 调 `pipeline.run`（约 30 秒预算，只给没暂停的段），追平后转入空闲；
// 空闲时每 5 秒看一次状态（只读的 `pipeline.status`，与上面的刷新同一份），本窗口的写命令完成后立即唤醒。
// 让行在 Rust 一侧：写命令开始前，Rust 置起进行中的 `pipeline.run` 的中断标志，核心在批边界收尾，至多等 5 秒；
// 关闭窗口时同样置起并等至多 2 秒。暂停是本窗口的会话状态：暂停某段时取消进行中的那次调用，再按新的段重新开始。

/** 每次调用的预算（秒）。 */
export const RUN_BUDGET_SECS = 30;
/** 空闲时多久看一次状态。 */
export const IDLE_MS = 5000;
let runSeq = 0;

/** 在 App 里调用一次：开始后台推进；返回停止函数。没有数据来源时什么也不做。 */
export function startRunner(): () => void {
  let stopped = false;
  let wakeUp: (() => void) | null = null;
  let current: { token: string; project: string; segments: string } | null = null;
  const wake = (): void => {
    wakeUp?.();
  };
  const sleep = (ms: number): Promise<void> =>
    new Promise((resolve) => {
      const timer = setTimeout(() => {
        wakeUp = null;
        resolve();
      }, ms);
      wakeUp = () => {
        clearTimeout(timer);
        wakeUp = null;
        resolve();
      };
    });
  const offWrite = onWriteDone(wake);

  // 切换项目或改了暂停：取消进行中的那次调用（核心在批边界收尾），循环按新的项目与段重新开始。
  const watcher = $effect.root(() => {
    $effect(() => {
      const project = app.currentId;
      const segments = JSON.stringify(SEGMENTS.filter((segment) => pipeline.paused[segment] !== true));
      if (current && (current.project !== project || current.segments !== segments)) {
        void cancelCall(current.token);
      }
      wake();
    });
  });

  const loop = async (): Promise<void> => {
    let backoff = 0;
    while (!stopped) {
      const source = pipelineSource();
      const project = app.currentId;
      if (!source || project === null || allPaused()) {
        await sleep(IDLE_MS);
        continue;
      }
      await refreshPipeline();
      const status = currentStatus();
      if (!hasWork(status, isPaused)) {
        backoff = 0;
        await sleep(IDLE_MS);
        continue;
      }
      runSeq += 1;
      const token = `pipeline-${runSeq}`;
      const segments = activeSegments();
      current = { token, project, segments: JSON.stringify(SEGMENTS.filter((segment) => !isPaused(segment))) };
      const outcome = await source.run({ budget_secs: RUN_BUDGET_SECS, ...(segments.length > 0 ? { segment: segments } : {}) }, token);
      current = null;
      if (stopped) {
        break;
      }
      await refreshPipeline();
      const run = outcome.data;
      const progressed = (run?.segments ?? []).some((segment) => segment.processed > 0);
      if (!outcome.ok || !run || (!progressed && !run.caught_up && !run.yielded && !run.interrupted)) {
        // 调用失败，或什么也没推进（别的程序占着锁）：退避再试。
        backoff = nextBackoff(backoff);
        await sleep(backoff);
        continue;
      }
      backoff = 0;
      if (run.yielded) {
        // 让给前台命令：等它结束（写命令完成会唤醒），至多一个空闲间隔。
        await sleep(IDLE_MS);
      }
    }
  };
  void loop();
  return () => {
    stopped = true;
    offWrite();
    watcher();
    if (current) {
      void cancelCall(current.token);
    }
    wake();
  };
}

/** 以 `withProject` 补上项目的参数（数据来源的核心实现用）。 */
export const scope = withProject;
