// 读取的先后（BUG-14，gui.md 第 13.29 节“回到上次的样子”、第 6.5 节阅读器）：打开或恢复一份资料时，
// 名单与预览先读，提及、子件、出处、是不是笔记、发现标识这些排在后面，不和它们一齐挤进核心。
//
// 三个档：
// - LIST：资料名单（doc.list）。回资料页时它最先读，上次打开的文档等它回来再读；
// - PREVIEW：阅读器的首屏正文（doc.show --content）。等名单回来再发；
// - REST：其余的读取。等名单与预览都回来再发。
//
// 低档的读取登记后（还在等也算）挡住比它高的档；回来（不论成败）就放行。等的期间页面关了（离开资料页、换了文档），
// 就不再发：`alive` 由调用方给。

export const LIST = 0;
export const PREVIEW = 1;
export const REST = 2;
export type Lane = typeof LIST | typeof PREVIEW | typeof REST;

export interface ReadOrder {
  /** 以 `lane` 档执行一次读取：先等比它低的档都回来；等完 `alive()` 为假时不执行，返回 null。 */
  run<T>(lane: Lane, alive: () => boolean, task: () => Promise<T>): Promise<T | null>;
  /** 各档在途（含排队中）的个数（测试用）。 */
  pending(): number[];
}

export function createReadOrder(defer: () => Promise<void> = () => new Promise((resolve) => setTimeout(resolve, 0))): ReadOrder {
  const counts = [0, 0, 0];
  let waiters: (() => void)[] = [];

  const blocked = (lane: Lane): boolean => counts.slice(0, lane).some((count) => count > 0);

  function wake(): void {
    const ready = waiters;
    waiters = [];
    for (const resolve of ready) {
      resolve();
    }
  }

  async function run<T>(lane: Lane, alive: () => boolean, task: () => Promise<T>): Promise<T | null> {
    counts[lane] = (counts[lane] ?? 0) + 1;
    try {
      // 同一轮里先后挂上的组件（资料页、阅读器、检视器）各自发读取：让一轮，名单与预览都先登记上。
      await defer();
      while (blocked(lane)) {
        await new Promise<void>((resolve) => waiters.push(resolve));
      }
      if (!alive()) {
        return null;
      }
      return await task();
    } finally {
      counts[lane] = (counts[lane] ?? 1) - 1;
      wake();
    }
  }

  return { run, pending: () => [...counts] };
}

/** 整个界面共用的一份。 */
export const readOrder = createReadOrder();
