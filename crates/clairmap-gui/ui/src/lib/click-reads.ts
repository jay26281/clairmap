// 用户点出来的读取与替它补细节的读取怎么排（gui.md 第 13 章“前端的先后”）：点击只留最后一次，补细节一条接一条。
// 不依赖界面状态的小工具，发现页用。

/** 只留最后一次：上一条还没回来时先不发，期间又点了几次只记最后那次。 */
export interface LatestOnly {
  /** 轮到了就执行 `read`；等的时候被后一次顶掉、或整个丢掉，返回 null，`read` 不执行。 */
  run<T>(read: () => Promise<T>): Promise<T | null>;
  /** 丢掉还在等的那次；已经发出的照常做完。 */
  drop(): void;
}

export function latestOnly(): LatestOnly {
  let busy = false;
  let waiting: ((go: boolean) => void) | null = null;
  const drop = (): void => {
    waiting?.(false);
    waiting = null;
  };
  return {
    drop,
    async run(read) {
      if (busy) {
        drop();
        if (!(await new Promise<boolean>((resolve) => (waiting = resolve)))) {
          return null;
        }
      }
      busy = true;
      try {
        return await read();
      } finally {
        const next = waiting;
        waiting = null;
        // 交给等着的那次时一直算在忙，中间不让别的插进来
        busy = next !== null;
        next?.(true);
      }
    },
  };
}

/** 一条做完再做下一条的队。 */
export interface OneByOne<T> {
  push(items: readonly T[]): void;
  /** 丢掉还没开始的；正在做的那条照常做完，之后接着做新放进来的。 */
  clear(): void;
}

export function oneByOne<T>(work: (item: T) => Promise<void>): OneByOne<T> {
  let queue: T[] = [];
  let running = false;
  const pump = async (): Promise<void> => {
    running = true;
    try {
      while (queue.length > 0) {
        await work(queue.shift() as T);
      }
    } finally {
      running = false;
    }
  };
  return {
    push(items) {
      queue.push(...items);
      if (!running) {
        void pump();
      }
    },
    clear() {
      queue = [];
    },
  };
}
