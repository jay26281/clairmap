// 后台推进的节奏（BUG-28）：追平后前端曾在 10 秒里连发 27 条 pipeline.run。
// 原因是 pipeline.run 返回“已追平”时仍判“直接发下一次”，回到循环开头读到的状态（排队中的旧状态，或核心两边说法不一）还说有待办，就又发。
// 这里用假时钟跑整个循环（lib/pipeline.ts 的 runLoop），锁住：追平后不立即重发；零进展一律退避；写命令结束时立即醒来。
// REQ: PLT-019
import { describe, expect, it } from "vitest";

import { afterRun, BUDGET_ONLY_LIMIT, budgetOnly, IDLE_MS, isRisk, type LoopDeps, type PipelineRun, type PipelineSegment, QUEUED_RETRY_LIMIT, runLoop } from "./pipeline";

const progressed = (caughtUp: boolean): PipelineRun => ({
  caught_up: caughtUp,
  segments: [{ segment: "parse", processed: 3, failed: 0, remaining: caughtUp ? 0 : 5, state: "running" }],
});
const nothing = (caughtUp: boolean): PipelineRun => ({
  caught_up: caughtUp,
  segments: [{ segment: "parse", processed: 0, failed: 0, remaining: 0, state: "idle" }],
});

/** 假时钟：sleep 记成定时器，由测试推进虚拟时间；wake() 让正在睡的那一觉立即结束。 */
function harness(options: { work: () => boolean; run: (count: number) => PipelineRun; paused?: LoopDeps["paused"] }) {
  let now = 0;
  let timer: { at: number; resolve: () => void } | null = null;
  const sends: number[] = [];
  const statusReads: number[] = [];
  let stopped = false;
  const deps: LoopDeps = {
    stopped: () => stopped,
    ready: () => true,
    refresh: async () => {
      statusReads.push(now);
    },
    hasWork: () => options.work(),
    ...(options.paused ? { paused: options.paused } : {}),
    run: async () => {
      sends.push(now);
      if (sends.length > 500) {
        stopped = true; // 防止写错时在零虚拟时间里死循环
      }
      return { ok: true, data: options.run(sends.length) };
    },
    sleep: (ms) =>
      new Promise<void>((resolve) => {
        timer = { at: now + ms, resolve };
      }),
  };
  const flush = async (): Promise<void> => {
    for (let index = 0; index < 200; index += 1) {
      await Promise.resolve();
    }
  };
  const done = runLoop(deps);
  return {
    sends,
    statusReads,
    get now() {
      return now;
    },
    /** 把虚拟时间推进到 until（毫秒）。 */
    async advance(until: number): Promise<void> {
      await flush();
      while (!stopped && timer && timer.at <= until) {
        const current = timer;
        timer = null;
        now = current.at;
        current.resolve();
        await flush();
      }
      now = Math.max(now, until);
    },
    /** 写命令结束、窗口回到前台、切换项目：叫醒正在睡的那一觉。 */
    async wake(): Promise<void> {
      const current = timer;
      timer = null;
      current?.resolve();
      await flush();
    },
    async stop(): Promise<void> {
      stopped = true;
      await this.wake();
      await done;
    },
  };
}

describe("后台推进不空转（BUG-28）", () => {
  it("plt_019 pipeline.run 返回已追平后不立即重发，等一个空闲间隔再看状态", () => {
    expect(afterRun(true, progressed(true))).toBe("idle");
    expect(afterRun(true, progressed(false))).toBe("again");
  });

  it("plt_019 状态一直说有待办（旧状态），返回已追平后 10 秒里不会连发", async () => {
    const loop = harness({ work: () => true, run: (count) => (count === 1 ? progressed(true) : nothing(true)) });
    await loop.advance(10_000);
    expect(loop.sends.length).toBeLessThanOrEqual(3);
    // 第一次之后至少隔一个空闲间隔才发第二次
    expect((loop.sends[1] ?? Infinity) - loop.sends[0]!).toBeGreaterThanOrEqual(IDLE_MS);
    await loop.stop();
  });

  it("plt_019 兜底：一次推进各段处理数都是 0、又没中断或让行，就照没进展退避，不管说没说追平", async () => {
    expect(afterRun(true, nothing(true))).toBe("backoff");
    expect(afterRun(true, nothing(false))).toBe("backoff");
    // 契约里不会出现的组合，只是多锁一种情况：processed 本来就“成功与失败都算”（contracts 的 SegmentRun），失败数单独不算进展
    expect(afterRun(true, { caught_up: false, segments: [{ segment: "parse", processed: 0, failed: 4, remaining: 0, state: "idle" }] })).toBe("backoff");
    // 例外照旧：让行等前台、取消回到开头、有进展接着发
    expect(afterRun(true, { ...nothing(true), yielded: true })).toBe("wait_foreground");
    expect(afterRun(true, { ...nothing(false), interrupted: true })).toBe("again");
    expect(afterRun(true, progressed(false))).toBe("again");

    const loop = harness({ work: () => true, run: () => nothing(false) });
    await loop.advance(5 * 60_000);
    const gaps = loop.sends.slice(1).map((at, index) => at - loop.sends[index]!);
    expect(gaps.slice(0, 7)).toEqual([5000, 10_000, 20_000, 40_000, 60_000, 60_000, 60_000]);
    await loop.stop();
  });

  it("plt_019 还有活排着却没推进：先每次只等 5 秒，连着几次推不动再翻倍；等锁与暂停的段照旧退避", async () => {
    const risk = (state: "queued" | "waiting_lock", blocked?: string): PipelineRun => ({
      caught_up: false,
      segments: [{ segment: "risk" as PipelineSegment, processed: 0, failed: 0, remaining: 6, state, ...(blocked ? { blocked } : {}) }],
    });
    const gapsOf = async (run: PipelineRun, until: number, paused?: LoopDeps["paused"]): Promise<number[]> => {
      const loop = harness({ work: () => true, run: () => run, ...(paused ? { paused } : {}) });
      await loop.advance(until);
      const gaps = loop.sends.slice(1).map((at, index) => at - loop.sends[index]!);
      await loop.stop();
      return gaps;
    };
    const steady = Array.from({ length: QUEUED_RETRY_LIMIT }, () => 5000);
    expect(await gapsOf(risk("queued"), 60_000)).toEqual([...steady, 10_000, 20_000]);
    expect(await gapsOf(risk("waiting_lock"), 35_000)).toEqual([5000, 10_000, 20_000]);
    expect(await gapsOf(risk("queued"), 35_000, isRisk)).toEqual([5000, 10_000, 20_000]);
    expect(await gapsOf(risk("queued", "project_newer"), 35_000)).toEqual([5000, 10_000, 20_000]);
    const stuck = await gapsOf({ ...risk("queued"), budget_reached: true }, 15_000);
    expect(stuck.slice(BUDGET_ONLY_LIMIT)).toEqual([5000, 5000, 5000]);
  });

  it("plt_019 兜底的例外：零进展但这次用完了预算（核心一直在干活，如单项的图谱投影或索引跨片），不算没进展", () => {
    // 核心一轮有进展就推到预算用完，没进展才提前收；所以预算用完时处理数全 0 也不是空转，且本来至多 30 秒一次
    expect(afterRun(true, { ...nothing(false), budget_reached: true })).toBe("again");
    expect(afterRun(true, { ...nothing(true), budget_reached: true })).toBe("idle");
    // 没用完预算就零进展（等锁、等待、沙箱不可用那种立即返回的）：照旧退避
    expect(afterRun(true, { ...nothing(false), budget_reached: false })).toBe("backoff");
    expect(afterRun(true, { ...nothing(true), budget_reached: false })).toBe("backoff");
  });

  it("plt_019 空闲那一觉在写命令结束时立即醒来：先取状态，有待办就马上推进", async () => {
    let work = true;
    const loop = harness({ work: () => work, run: (count) => (count === 1 ? progressed(true) : nothing(false)) });
    await loop.advance(100);
    expect(loop.sends).toEqual([0]);
    // 追平后在睡空闲间隔；这时来了一次新导入（写命令），结束时叫醒
    work = true;
    const readsBefore = loop.statusReads.length;
    await loop.wake();
    expect(loop.statusReads.length).toBeGreaterThan(readsBefore);
    expect(loop.sends.length).toBe(2);
    expect(loop.sends[1]).toBeLessThan(IDLE_MS);
    work = false;
    await loop.stop();
  });

  it("plt_019 连续用满预算却零进展：超过上限后改按没进展退避，有处理数就重新计（BUG-29）", async () => {
    const stuck: PipelineRun = { ...nothing(false), budget_reached: true };
    expect(budgetOnly(stuck)).toBe(true);
    expect(budgetOnly(progressed(false))).toBe(false);
    expect(budgetOnly({ ...stuck, yielded: true })).toBe(false);
    // 每次调用用掉 30 秒（在假时钟上靠 sleep 模拟不了，这里只看发送的间隔）：前 BUDGET_ONLY_LIMIT 次接着发，之后退避
    const loop = harness({ work: () => true, run: () => stuck });
    await loop.advance(60_000);
    const gaps = loop.sends.slice(1).map((at, index) => at - loop.sends[index]!);
    expect(gaps.slice(0, BUDGET_ONLY_LIMIT)).toEqual(Array.from({ length: BUDGET_ONLY_LIMIT }, () => 0));
    expect(gaps[BUDGET_ONLY_LIMIT]).toBe(5000);
    await loop.stop();
    // 中间有一次推进了：重新计
    let count = 0;
    const mixed = harness({ work: () => true, run: () => (++count === 3 ? progressed(false) : stuck) });
    await mixed.advance(0);
    expect(mixed.sends.length).toBeGreaterThan(BUDGET_ONLY_LIMIT + 1);
    await mixed.stop();
  });

  it("plt_019 让行（yielded）不算进“连续用满预算”的计数，也不清零：连续几次让行后正常推进不进退避（BUG-29）", async () => {
    const stuck: PipelineRun = { ...nothing(false), budget_reached: true };
    const yielded: PipelineRun = { ...nothing(false), yielded: true };
    // 前台写命令让后台让行几次之后，来一次正常推进：直接接着发，不退避（让行在假时钟上不等，计数照旧）
    const plan1 = [yielded, yielded, yielded, yielded, yielded, progressed(false), nothing(false)];
    const loop1 = harness({ work: () => true, run: (count) => plan1[count - 1] ?? nothing(false) });
    await loop1.advance(5 * IDLE_MS);
    expect(loop1.sends.length).toBe(7);
    await loop1.stop();
    // 用满预算的零进展中间夹着让行：让行既不累加也不清零，第 4 次用满预算之后退避（第 6 次调用）
    const plan2 = [stuck, stuck, yielded, stuck, yielded, stuck];
    const loop2 = harness({ work: () => true, run: (count) => plan2[count - 1] ?? stuck });
    await loop2.advance(2 * IDLE_MS);
    expect(loop2.sends.length).toBe(6);
    const sixth = loop2.sends[5]!;
    await loop2.advance(sixth + 5000);
    expect(loop2.sends.length).toBe(7);
    expect(loop2.sends[6]! - sixth).toBe(5000);
    await loop2.stop();
  });
});

describe("取状态的时候情况变了", () => {
  it("plt_019 取完状态、发推进之前再核一次能不能发", async () => {
    let ready = true;
    let stopped = false;
    let sends = 0;
    await runLoop({
      stopped: () => stopped,
      ready: () => ready,
      refresh: () => {
        // 取状态期间换到了要升级的项目，或开始了前台写命令
        ready = false;
        return Promise.resolve();
      },
      hasWork: () => true,
      run: () => {
        sends += 1;
        stopped = true;
        return Promise.resolve({ ok: true, data: nothing(true) });
      },
      sleep: () => {
        stopped = true;
        return Promise.resolve();
      },
    });
    expect(sends).toBe(0);
  });
});

describe("处理结果时抛错", () => {
  // REQ: PLT-019
  it.each(["run", "refresh", "turned"] as const)("%s 抛错：记下原因、退避，之后照样推进", async (where) => {
    let stopped = false;
    let broken = true;
    const sleeps: number[] = [];
    const turns: { next: string; message?: string }[] = [];
    const told: string[] = [];
    let sends = 0;
    const fail = (at: string): void => {
      if (broken && at === where) {
        broken = false;
        throw new TypeError("entities is not iterable");
      }
    };
    await runLoop({
      stopped: () => stopped,
      ready: () => true,
      refresh: async () => fail("refresh"),
      hasWork: () => true,
      run: async () => {
        fail("run");
        sends += 1;
        stopped = sends >= 2;
        return { ok: true, data: progressed(false) };
      },
      turned: (next, outcome) => {
        fail("turned");
        turns.push({ next, ...(outcome.error ? { message: outcome.error.message } : {}) });
      },
      failed: (message) => void told.push(message),
      sleep: async (ms) => {
        sleeps.push(ms);
        stopped ||= sleeps.length > 20;
      },
    });
    expect(sends, "出错以后还会接着推进").toBe(2);
    expect(sleeps[0]).toBeGreaterThan(0);
    expect(turns.some((turn) => turn.next === "backoff" && turn.message?.includes("界面处理后台结果时出错"))).toBe(true);
    expect(told, "要告诉用户，不能一声不响").toHaveLength(1);
    expect(told[0], "出错的原文只进控制台").not.toContain("iterable");
  });
});
