// 后台流水线在界面里的共享状态（gui.md 第 6.16 节）：当前项目的 `pipeline.status`、本窗口的暂停，以及刷新节奏。
// 面板开着时每 2 秒刷新，关着时随顶栏每 5 秒；切换项目立即重取。暂停是本窗口这次打开期间的会话状态，不持久化。

import { app, availableAll, call, callBackground, cancelCall, foregroundBusy, onWriteDone, pushNotice, withProject } from "./state.svelte";
import { coreSource, hasWork, isRisk, mockSource, overall, type Overall, PIPELINE_COMMANDS, type RiskMark, riskReached, runLoop, SEGMENTS, type Stall, stallOf, type PipelineSegment, type PipelineSource, type PipelineStatus } from "./pipeline";
import type { Outcome } from "./ipc";
import { t } from "./i18n";

let mock: PipelineSource | null = null;

/**
 * 流水线的数据来源：核心有全部 pipeline.* 时用核心；走查构建（--mode pipeline-mock）用模拟；
 * 都没有时为 null：面板退回原来的写法，顶栏、检索与实体页不显示进度。
 */
let core: PipelineSource | null = null;

export function pipelineSource(): PipelineSource | null {
  if (availableAll(PIPELINE_COMMANDS)) {
    core ??= coreSource(call, withProject, callBackground);
    return core;
  }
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
  /** 后台做过几次风险：发现页与概览据此看出“两次刷新之间就做完了”。 */
  riskRuns: 0,
  /** 顶上写的风险份数（`riskReached`）。 */
  risk: null as RiskMark | null,
  /** 后台白跑了一轮、正隔一会儿再试：是哪个项目、为什么。有进展就清掉。 */
  stall: null as (Stall & { projectId: string }) | null,
  /** 本窗口的后台推进正在跑。 */
  running: false,
});

/** 能不能在后台任务面板里看某段的失败项（原因与重试）。 */
export function failuresViewable(): boolean {
  return pipelineSource() !== null;
}


/** 当前项目的状态；项目刚切换、还没取到时为 null。 */
export function currentStatus(): PipelineStatus | null {
  return pipeline.projectId === app.currentId ? pipeline.status : null;
}

/** 当前项目的后台为什么在歇着；没歇着时为 null。 */
export function currentStall(): Stall | null {
  return pipeline.stall?.projectId === app.currentId ? pipeline.stall : null;
}

let wakeRunner: (() => void) | null = null;

/** 用户点了“继续”：后台不等退避到点，马上再试。 */
export function nudgeRunner(): void {
  wakeRunner?.();
}

export function isPaused(segment: PipelineSegment): boolean {
  return pipeline.paused[segment] === true;
}

export function allPaused(): boolean {
  return SEGMENTS.every((segment) => isPaused(segment));
}

/** 暂停了任意一段（含整体暂停）：这时后台调用的 `segment` 列表里没有风险段，风险段也跟着停了（R1-1）。 */
export function anyPaused(): boolean {
  return SEGMENTS.some((segment) => isPaused(segment));
}

/** 顶栏与面板顶上的总进度；还没取到状态时为 null。两处用同一个，写的话才一样。 */
export function currentOverall(): Overall | null {
  const status = currentStatus();
  return status ? overall(status, { paused: anyPaused(), allPaused: allPaused(), riskDone: pipeline.risk?.done, resting: currentStall() !== null, ownRun: pipeline.running }) : null;
}

/** 后台现在不推这一段。风险段没有自己的开关，暂停了任意一段它就跟着停。 */
function stopsNow(segment: PipelineSegment): boolean {
  return isRisk({ segment }) ? anyPaused() : isPaused(segment);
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
/** 正在取的时候刚做完一件事：那一次可能是做完之前读的，取完马上再取一次，不等下一轮定时。 */
let again = false;

let reading: Promise<unknown> | null = null;

/** 取到一次从现在开始读的状态。正在取的那次可能是之前发的，等它回来再取。 */
export async function freshPipeline(): Promise<void> {
  await refreshPipeline(true);
  while (reading) {
    await reading;
  }
}

/** 取一次当前项目的状态。`after`：刚做完一件事，撞上正在取的也要补一次。 */
export function refreshPipeline(after = false): Promise<Outcome<PipelineStatus> | null> {
  const run = readPipeline(after);
  if (inflight && !reading) {
    // 出错的由发起的人处理，这里只等它结束
    reading = run.catch(() => null);
  }
  return run;
}

async function readPipeline(after: boolean): Promise<Outcome<PipelineStatus> | null> {
  const source = pipelineSource();
  const project = app.currentId;
  // 项目库还在升级：这时取状态只会报版本不匹配，或和升级抢同一把锁。
  if (!source || project === null || app.opening) {
    return null;
  }
  if (inflight) {
    // 定时来的撞上就丢掉。都补读的话，状态读得慢时两个定时器会互相撞、一直读下去。
    again ||= after;
    return null;
  }
  inflight = true;
  try {
    const outcome = await source.status();
    if (app.currentId === project && outcome.data) {
      pipeline.risk = riskReached(pipeline.projectId === project ? pipeline.risk : null, outcome.data);
      pipeline.status = outcome.data;
      pipeline.projectId = project;
    }
    return outcome;
  } finally {
    inflight = false;
    reading = null;
    if (again) {
      again = false;
      void refreshPipeline();
    }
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
    // 这一次出错也接着定时取，不然进度停在那里不再动。
    await refreshPipeline().catch((error: unknown) => console.error("pipeline.status", error));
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

// —— 后台推进（gui.md 第 6.16 节“后台推进”，ADR-0052 D174 第 4 点；协调方 2026-12-13 定：前端循环 + Rust 侧让行） ——
//
// - 有待办时不经过定时器：上一次 `pipeline.run` 返回、还有待办，就在返回后直接发下一次（每次约 30 秒预算，只给没暂停的段），
//   窗口在后台时 WebView 的定时器降频不影响推进速度。
// - 没有可做的事时每 5 秒看一次状态（只读的 `pipeline.status`）；本窗口的写命令完成、窗口重新获得焦点、页面重新可见时立即看一次。
//   定时器降频只影响这一步。
// - 让行在 Rust 一侧：写命令开始前，Rust 置起进行中的 `pipeline.run` 的让行标志，核心在批边界收尾（结果 `yielded`），
//   至多等 5 秒；超时照常执行前台命令。关闭窗口时同样置起，并取消（`cancel_all`），等至多 2 秒。
// - 让行是等待、不是失败（BUG-11）：收到 `yielded` 不重发、不退避，等写命令结束时唤醒；本窗口有写命令在跑时
//   （`foregroundBusy`）这个循环不发 `pipeline.status` 与 `pipeline.run`（`watchPipeline` 的定时刷新另算，照常发）。`interrupted` 只表示取消（切换项目、关窗口）。
// - 暂停是本窗口的会话状态：整体暂停就不再发起 `pipeline.run`；每段的暂停用 `segment` 参数排除那一段。
//   正在跑的那一次不强行中断，在预算或批边界收尾；切换项目时取消它，改跟新项目。

/** 每次调用的预算（秒）。 */
export const RUN_BUDGET_SECS = 30;
let runSeq = 0;

/** 在 App 里调用一次：开始后台推进；返回停止函数。没有数据来源时什么也不做。 */
export function startRunner(): () => void {
  let stopped = false;
  let wakeUp: (() => void) | null = null;
  let current: { token: string; project: string } | null = null;
  let ran = "";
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
  wakeRunner = wake;
  const offWrite = onWriteDone(wake);
  // 窗口重新获得焦点、页面重新可见：立即看一次状态。
  const onFocus = (): void => wake();
  const onVisible = (): void => {
    if (document.visibilityState === "visible") {
      wake();
    }
  };
  window.addEventListener("focus", onFocus);
  document.addEventListener("visibilitychange", onVisible);

  // 切换项目：取消进行中的那次调用（核心在批边界收尾），改跟新项目。改了暂停只唤醒，不中断正在跑的那一次。
  const watcher = $effect.root(() => {
    $effect(() => {
      const project = app.currentId;
      // 升级完放出页面时也醒，不等下一轮定时。
      void app.opening;
      void JSON.stringify(pipeline.paused);
      if (current && current.project !== project) {
        void cancelCall(current.token);
      }
      wake();
    });
  });

  // 循环本身在 lib/pipeline.ts 的 runLoop（可在 Node 里用假时钟测）；这里接上真实的状态、调用与可唤醒的睡眠。
  const loop = (): Promise<void> =>
    runLoop({
      stopped: () => stopped,
      ready: () => pipelineSource() !== null && app.currentId !== null && !app.opening && !allPaused() && !foregroundBusy(),
      refresh: async (after) => {
        await refreshPipeline(after);
      },
      hasWork: () => hasWork(currentStatus(), stopsNow),
      turned: (next, outcome) => {
        if (next !== "wait_foreground") {
          pipeline.stall = next === "backoff" ? { ...stallOf(outcome), projectId: ran } : null;
        }
      },
      failed: (message) => pushNotice(message, { key: "pipeline-loop" }),
      paused: (segment) => stopsNow(segment.segment),
      run: async () => {
        const source = pipelineSource();
        const project = app.currentId;
        if (!source || project === null) {
          return { ok: false };
        }
        runSeq += 1;
        const token = `pipeline-${runSeq}`;
        const segments = activeSegments();
        current = { token, project };
        ran = project;
        const risky = currentStatus()?.segments.some((segment) => (segment.segment as string) === "risk" && (segment.state === "queued" || segment.state === "running"));
        pipeline.running = true;
        const outcome = await source.run({ budget_secs: RUN_BUDGET_SECS, ...(segments.length > 0 ? { segment: segments } : {}) }, token).finally(() => {
          pipeline.running = false;
          current = null;
        });
        if (risky) {
          pipeline.riskRuns += 1;
        }
        if (outcome.data?.reparse_changed?.unavailable && app.currentId === project) {
          pushNotice(t("readingUpdates.unavailable"), { key: "reading-updates-unavailable", sticky: false, projectId: project });
        }
        return outcome;
      },
      sleep,
    });
  void loop();
  return () => {
    stopped = true;
    wakeRunner = null;
    offWrite();
    window.removeEventListener("focus", onFocus);
    document.removeEventListener("visibilitychange", onVisible);
    watcher();
    if (current) {
      void cancelCall(current.token);
    }
    wake();
  };
}

/** 以 `withProject` 补上项目的参数（数据来源的核心实现用）。 */
export const scope = withProject;
